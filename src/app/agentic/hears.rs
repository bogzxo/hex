//! What the programs of the chats say, as it goes into the chats: words, steps, changes, and all of that for the agents that a
//! program has started itself, each in a chat below the one that it works for.

use super::*;
use crate::app::HexApp;

/// What was heard in a frame and is dealt with once all of it is in the chats.
#[derive(Default)]
pub(super) struct Heard {
    alerts: Vec<String>,
    /// The chat of the program, the one who asks, and what.
    asks: Vec<(u64, u64, Question)>,
    withdrawn: Vec<(u64, u64)>,
    signed_out: Option<ProviderKind>,
    learnt: Vec<(ProviderKind, Vec<Model>)>,
    has_session: bool,
    finished: Vec<u64>,
}

/// Takes out the rows of calls that a program told of and that never came, because it has refused them itself.
fn without_untold(chat: &mut Chat) {
    chat.messages.retain(|message| message.step.is_some() || message.role != Role::Tool || message.text != steps::ROW);
}

impl HexApp {
    /// Once a frame: what the turns have said since.
    pub(super) fn agentic_poll_turns(&mut self) {
        self.agentic_look_after_programs();
        if self.agentic_state.turns.is_empty() {
            return;
        }
        let ids: Vec<u64> = self.agentic_state.turns.keys().copied().collect();
        let mut heard = Heard::default();
        for id in ids {
            let Some(events) = self.agentic_state.turns.get_mut(&id).map(Turn::poll).filter(|events| !events.is_empty()) else { continue };
            let Some(read) = self.agentic_state.fleet.chat(id).map(|chat| chat.messages.len()) else {
                self.agentic_state.turns.remove(&id);
                continue;
            };
            self.agentic_state.unsaved = true;
            let says_more = events.iter().all(|event| matches!(event, DriverEvent::MoreText(_)));
            if let Some(keeping) = self.agentic_state.honest.keeping.get_mut(&id) {
                keeping.has_news |= events.iter().any(|event| matches!(event, DriverEvent::Tool(_) | DriverEvent::HexTool { .. } | DriverEvent::Change { .. } | DriverEvent::Of(..)));
            }
            for event in events {
                self.agentic_hears(id, id, event, &mut heard);
            }
            let is_shown = self.agentic_state.fleet.selected == Some(id);
            if let Some(chat) = self.agentic_state.fleet.chat_mut(id).filter(|chat| !is_shown && !chat.is_helper()) {
                chat.unread += chat.messages.len().saturating_sub(read) as u32;
            }
            if says_more {
                self.agentic_state.says_more = true;
            } else {
                self.agentic_state.dirty = true;
            }
        }
        self.agentic_heard(heard);
    }

    /// Does what follows from what was heard.
    fn agentic_heard(&mut self, mut heard: Heard) {
        if self.agentic_is_ending() {
            // The programs are on their way out, so nobody has to answer them any more.
            heard.asks.clear();
            heard.signed_out = None;
        }
        for (kind, models) in heard.learnt {
            if self.agentic_state.models.learn(kind, models, Self::agentic_models_file().as_deref()) {
                self.agentic_state.dirty = true;
            }
        }
        for (chat, number) in heard.withdrawn {
            self.agent_tools_withdraw(chat, number);
        }
        for (chat, by, question) in heard.asks {
            self.agentic_program_asks(chat, by, question);
        }
        if let Some(kind) = heard.signed_out {
            self.agentic_offer_sign_in(kind);
        }
        if heard.has_session {
            self.agentic_save_chats();
        }
        if !heard.finished.is_empty() {
            for id in heard.finished {
                self.agent_tools_turn_ended(id);
                // The model on this computer has no program that would keep the way to the tools.
                if !self.agentic_state.programs.contains_key(&id) {
                    self.agent_tools_program_ended(id);
                }
                self.agentic_turn_finished(id);
            }
            self.agentic_save_chats();
        }
        // An error that something can be done about, as a card and not only as a line in the chat.
        for alert in heard.alerts {
            self.set_status(alert, true);
        }
    }

    /// Something that the program of `id` says about the chat `of`, which is the same one or one of its agents.
    fn agentic_hears(&mut self, id: u64, of: u64, event: DriverEvent, heard: &mut Heard) {
        let now = clock_ms();
        match event {
            DriverEvent::Of(name, event) => {
                // What it says of one that was taken out of the list goes nowhere.
                if let Some(helper) = self.agentic_state.fleet.inside(id, &name) {
                    self.agentic_hears(id, helper, *event, heard);
                }
                return;
            }
            DriverEvent::HelperBegan { id: name, of: above, name: title, task } => return self.agentic_helper_begins(id, &name, above, &title, &task),
            DriverEvent::HelperEnded { id: name, state, answer } => {
                if let Some(helper) = self.agentic_state.fleet.inside(id, &name) {
                    heard.asks.retain(|(_, by, _)| *by != helper);
                    self.agentic_helper_ends(helper, state, answer);
                }
                return;
            }
            DriverEvent::HexTool { tool, says } => return self.agentic_call_is_told(id, of, &tool, &says),
            DriverEvent::Asks(question) => {
                heard.asks.push((id, of, question));
                return;
            }
            DriverEvent::Withdrawn(number) => {
                heard.asks.retain(|(chat, _, question)| (*chat, question.number) != (id, number));
                heard.withdrawn.push((id, number));
                return;
            }
            DriverEvent::Finished { code } => return self.agentic_turn_ends(id, code, heard),
            DriverEvent::Change { path, tool, old, new } => {
                let root = self.primary_root();
                if let Some(journal) = self.agentic_state.honest.journals.get_mut(&id) {
                    journal.touched(&agent_path(root.as_deref(), &path), &tool, &old, &new);
                }
                self.agent_tools_wrote(&agent_path(root.as_deref(), &path), of, &new);
                // The turn takes back what its agents have changed as well, so the chat keeps it for them.
                if let Some(chat) = self.agentic_state.fleet.chat_mut(id) {
                    chat.changes.push(FileChange { path, tool, old, new, by: Some(of).filter(|of| *of != id), ..FileChange::default() });
                }
                return;
            }
            _ => {}
        }
        let Some(chat) = self.agentic_state.fleet.chat_mut(of) else { return };
        match event {
            DriverEvent::Heard => chat.heard_ms = Some(now),
            DriverEvent::Text(text) => chat.messages.push(Message::new(Role::Agent, text, now)),
            // The person may have said something in the middle of it.
            DriverEvent::MoreText(text) => match chat.messages.iter_mut().rev().find(|message| message.role != Role::User) {
                Some(last) if last.role == Role::Agent => last.text.push_str(&text),
                _ => chat.messages.push(Message::new(Role::Agent, text, now)),
            },
            DriverEvent::SignedOut => {
                let mut message = Message::new(Role::Notice, chat.provider.not_signed_in(), now);
                message.error = true;
                chat.messages.push(message);
                chat.state = ChatState::Failed;
                heard.signed_out = Some(chat.provider);
            }
            DriverEvent::Tool(text) => chat.messages.push(Message::new(Role::Tool, text, now)),
            DriverEvent::Models(models) => heard.learnt.push((chat.provider, models)),
            DriverEvent::Commands(commands) => drop(self.agentic_state.offered.insert(chat.provider, commands)),
            DriverEvent::Plan(items) => chat.plan = items,
            DriverEvent::Session(session) => {
                // Without it nobody could carry the chat on.
                heard.has_session |= chat.session.as_ref() != Some(&session);
                chat.session = Some(session);
            }
            DriverEvent::Cost(cost) => chat.cost += cost,
            DriverEvent::Used(used) => {
                chat.tokens += used.tokens;
                chat.read_again += used.again;
                for (known, new) in chat.context.iter_mut().zip([used.context, used.fits]) {
                    *known = if new > 0 { new } else { *known };
                }
            }
            DriverEvent::Notice(text) => chat.messages.push(Message::new(Role::Notice, text, now)),
            DriverEvent::Retry(text) => {
                chat.messages.pop_if(|last| last.role == Role::Notice && last.text.ends_with(AGAIN));
                chat.messages.push(Message::new(Role::Notice, text, now));
            }
            DriverEvent::Failed(text) => {
                if text.starts_with("Llama.cpp stopped") {
                    heard.alerts.push(text.clone());
                }
                let mut message = Message::new(Role::Notice, text, now);
                message.error = true;
                chat.messages.push(message);
                chat.state = ChatState::Failed;
            }
            _ => {}
        }
    }

    fn agentic_turn_ends(&mut self, id: u64, code: Option<i32>, heard: &mut Heard) {
        // Nobody will say any more how they came out.
        let was_stopped = self.agentic_state.fleet.chat(id).is_some_and(|chat| chat.state == ChatState::Stopped);
        let state = if code == Some(0) && !was_stopped { ChatState::Done } else { ChatState::Stopped };
        for agent in self.agentic_state.fleet.agents_of(id) {
            if self.agentic_state.fleet.chat(agent).is_some_and(|agent| agent.is_inside() && agent.is_running()) {
                self.agentic_helper_ends(agent, state, None);
            }
        }
        if let Some(chat) = self.agentic_state.fleet.chat_mut(id) {
            chat.turn_ends(clock_ms());
            without_untold(chat);
            if chat.is_running() {
                chat.state = if code.unwrap_or(0) == 0 { ChatState::Done } else { ChatState::Failed };
            }
        }
        self.agentic_state.calls.remove(&id);
        self.agentic_state.turns.remove(&id);
        heard.finished.push(id);
    }

    // -- agents of a program -------------------------------------------------------------

    /// The program of `id` has started an agent, or has given one that was done another task.
    fn agentic_helper_begins(&mut self, id: u64, name: &str, above: Option<String>, title: &str, task: &str) {
        let now = clock_ms();
        let fleet = &mut self.agentic_state.fleet;
        let helper = match fleet.inside(id, name) {
            Some(helper) => {
                if let Some(chat) = fleet.chat_mut(helper).filter(|_| !task.is_empty()) {
                    let from = chat.helper.as_ref().map(|helper| helper.of);
                    chat.messages.push(Message { from, ..Message::new(Role::User, task, now) });
                }
                helper
            }
            None => {
                let above = above.and_then(|above| fleet.inside(id, &above)).unwrap_or(id);
                let Some(helper) = fleet.new_helper(above, Some(name.to_owned()), title, task, now) else { return };
                let title = fleet.chat(helper).map(|chat| chat.title.clone()).unwrap_or_default();
                // What one of its commands writes can't be told apart from what the chat does meanwhile.
                if let Some(journal) = self.agentic_state.honest.journals.get_mut(&id) {
                    journal.is_beside(helper);
                }
                if let Some(above) = fleet.chat_mut(above) {
                    above.messages.push(Message::of_agent(helper, &title, now));
                }
                helper
            }
        };
        if let Some(chat) = fleet.chat_mut(helper) {
            (chat.state, chat.turn_began_ms) = (ChatState::Working, Some(now));
        }
    }

    /// An agent of a program is over.
    fn agentic_helper_ends(&mut self, helper: u64, state: ChatState, answer: Option<String>) {
        self.agent_tools_agent_ended(helper);
        let now = clock_ms();
        let Some(chat) = self.agentic_state.fleet.chat_mut(helper) else { return };
        chat.turn_ends(now);
        chat.state = state;
        without_untold(chat);
        let Some(answer) = answer.filter(|answer| !answer.trim().is_empty()) else { return };
        if state == ChatState::Failed {
            let mut why = Message::new(Role::Notice, answer, now);
            why.error = true;
            chat.messages.push(why);
        } else if chat.messages.iter().rev().find(|message| message.role == Role::Agent).is_none_or(|last| last.text.trim() != answer.trim()) {
            chat.messages.push(Message::new(Role::Agent, answer, now));
        }
    }

    // -- calls of tools of Hex -----------------------------------------------------------

    /// A program tells that `who` calls a tool of Hex.
    fn agentic_call_is_told(&mut self, id: u64, who: u64, tool: &str, says: &str) {
        let Some(number) = self.agentic_state.calls.entry(id).or_default().told(who, tool, says) else {
            if let Some(chat) = self.agentic_state.fleet.chat_mut(who) {
                chat.messages.push(Message::new(Role::Tool, steps::ROW, clock_ms()));
            }
            return;
        };
        if who == id {
            return;
        }
        // The call was here first, and its row went to the chat.
        let is_it = |message: &Message| message.step.as_ref().is_some_and(|step| step.number == number);
        let row = self.agentic_state.fleet.chat_mut(id).and_then(|chat| chat.messages.iter().rposition(is_it).map(|at| chat.messages.remove(at)));
        if let Some(chat) = self.agentic_state.fleet.chat_mut(id) {
            chat.changes.iter_mut().filter(|change| change.call == number).for_each(|change| change.by = Some(who));
        }
        if let Some((row, chat)) = row.zip(self.agentic_state.fleet.chat_mut(who)) {
            chat.messages.push(row);
        }
        self.agent_tools_call_is_of(number, who);
    }

    /// A call of a tool of Hex begins or ends: its row in the chat of the one who makes it.
    pub(in crate::app) fn agentic_step(&mut self, id: u64, step: Step) {
        let now = clock_ms();
        let is_at_work = self.agentic_state.turns.contains_key(&id);
        self.agentic_state.unsaved = true;
        self.agentic_state.dirty = true;
        if let Some(keeping) = self.agentic_state.honest.keeping.get_mut(&id) {
            keeping.has_news = true;
        }
        let calls = is_at_work.then(|| self.agentic_state.calls.entry(id).or_default());
        let who = calls.and_then(|calls| if step.runs { calls.came(step.number, &step.tool, &step.says) } else { calls.who(step.number) }).unwrap_or(id);
        let Some(chat) = self.agentic_state.fleet.chat_mut(who) else { return };
        let is_it = |message: &&mut Message| message.step.as_ref().is_some_and(|there| there.runs && there.number == step.number);
        let is_told = |message: &&mut Message| message.role == Role::Tool && message.step.is_none() && message.text == steps::ROW;
        let row = Message::of_step(step.clone(), now);
        if let Some(there) = chat.messages.iter_mut().rev().find(is_it) {
            *there = Message { at_ms: there.at_ms, ..row };
        } else if let Some(waits) = chat.messages.iter_mut().find(is_told).filter(|_| step.runs) {
            *waits = row;
        } else {
            chat.messages.push(row);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agentic::driver::Used;
    use crate::app::args::LaunchOptions;

    fn hears(app: &mut HexApp, chat: u64, events: Vec<DriverEvent>) -> Heard {
        let mut heard = Heard::default();
        for event in events {
            app.agentic_hears(chat, chat, event, &mut heard);
        }
        heard
    }

    fn of(name: &str, event: DriverEvent) -> DriverEvent {
        DriverEvent::Of(name.to_owned(), Box::new(event))
    }

    fn began(id: &str, above: Option<&str>, name: &str) -> DriverEvent {
        DriverEvent::HelperBegan { id: id.to_owned(), of: above.map(str::to_owned), name: name.to_owned(), task: format!("Do what {name} does") }
    }

    /// Those that a program has started itself stand below its chat with all that they say and do.
    #[test]
    fn the_agents_of_a_program_get_chats_of_their_own() {
        let mut app = HexApp::new(LaunchOptions::default());
        app.agentic_state.looked = true;
        let chat = app.agentic_state.fleet.new_chat(ProviderKind::ClaudeCode, 1);
        app.agentic_state.fleet.chat_mut(chat).expect("the chat").state = ChatState::Working;
        let used = Used { tokens: 500, again: 0, context: 0, fits: 0 };
        let push = Question { number: 1, says: "wants to run `git push`".to_owned(), about: About::Command("git push".to_owned()) };
        let heard = hears(
            &mut app,
            chat,
            vec![
                DriverEvent::Text("I share it out.".to_owned()),
                began("a", None, "Search"),
                began("b", None, "Test"),
                began("c", Some("a"), "Deeper"),
                of("a", DriverEvent::Text("I look.".to_owned())),
                of("a", DriverEvent::Used(used)),
                of("c", DriverEvent::Tool("Grep left".to_owned())),
                of("b", DriverEvent::Asks(push)),
                of("nobody", DriverEvent::Text("lost".to_owned())),
                of("b", DriverEvent::Change { path: "a.hor".to_owned(), tool: "Edit".to_owned(), old: "1".to_owned(), new: "2".to_owned() }),
            ],
        );
        let fleet = &app.agentic_state.fleet;
        let [search, test, deeper] = ["a", "b", "c"].map(|name| fleet.inside(chat, name).expect("it is there"));
        assert_eq!((fleet.agents_of(chat), fleet.line_of(deeper)), (vec![search, deeper, test], vec![deeper, search, chat]));
        assert_eq!((fleet.chat(search).expect("it").title.as_str(), fleet.chat(search).expect("it").task(), fleet.chat(search).expect("it").tokens), ("Search", "Do what Search does", 500));
        let texts = |id: u64| app.agentic_state.fleet.chat(id).expect("it").messages.iter().map(|message| message.text.as_str()).collect::<Vec<_>>();
        assert_eq!((texts(search).last(), texts(deeper).last()), (Some(&"I look."), Some(&"Grep left")));
        assert_eq!(fleet.chat(chat).expect("it").messages.iter().filter_map(|message| message.agent).collect::<Vec<_>>(), [search, test]);
        let families = fleet.families();
        let changes = |id: u64| families.changes(id).len();
        assert_eq!([chat, search, test].map(changes), [1, 0, 1], "a change is of the one who made it");
        assert!(matches!(heard.asks[..], [(program, by, _)] if program == chat && by == test));

        app.agentic_heard(heard);
        let asks = app.agent_tools_asks(test);
        assert!(asks.len() == 1 && app.agent_tools_wants(test).is_some_and(|wants| wants.contains("git push")), "it is the agent that asks");

        // One ends with an answer, one without a word, and the last one when the turn is over.
        let answer = |text: &str| Some(text.to_owned());
        let ended = |id: &str, state: ChatState, answer: Option<String>| DriverEvent::HelperEnded { id: id.to_owned(), state, answer };
        let heard = hears(&mut app, chat, vec![ended("c", ChatState::Failed, answer("no room")), ended("a", ChatState::Done, answer("Found it.")), DriverEvent::Finished { code: Some(0) }]);
        app.agentic_heard(heard);
        let is = |id: u64| app.agentic_state.fleet.chat(id).expect("it");
        assert_eq!([chat, search, test, deeper].map(|id| is(id).state), [ChatState::Done, ChatState::Done, ChatState::Done, ChatState::Failed]);
        assert_eq!((is(search).answer(), is(deeper).messages.last().map(|last| (last.text.as_str(), last.error))), (Some("Found it."), Some(("no room", true))));
        assert!(app.agent_tools_asks(test).is_empty(), "nobody waits for that answer any more");
    }

    /// The way in knows only the chat, and the program tells which agent it was, before the call or after it.
    #[test]
    fn a_call_of_a_tool_stands_with_the_agent_that_makes_it() {
        let mut app = HexApp::new(LaunchOptions::default());
        app.agentic_state.looked = true;
        let chat = app.agentic_state.fleet.new_chat(ProviderKind::ClaudeCode, 1);
        drop(hears(&mut app, chat, vec![began("a", None, "Search")]));
        let agent = app.agentic_state.fleet.inside(chat, "a").expect("it is there");
        app.agentic_state.calls.insert(chat, Calls::default());
        let looks = |number: u64, path: &str| Step::begins(number, "read_file", serde_json::json!({ "path": path }).as_object().expect("an object"));
        let told = |path: &str| DriverEvent::hex_tool("read_file", serde_json::json!({ "path": path }).as_object().expect("an object"));
        let count = |app: &HexApp, id: u64| app.agentic_state.fleet.chat(id).expect("it").messages.iter().filter(|message| message.step.is_some()).count();
        // First here, then told.
        let step = looks(1, "a.hor");
        app.agentic_state.calls.entry(chat).or_default().came(1, &step.tool, &step.says);
        app.agentic_state.fleet.chat_mut(chat).expect("it").messages.push(Message::of_step(step, 1));
        assert_eq!((count(&app, chat), count(&app, agent)), (1, 0));
        drop(hears(&mut app, chat, vec![of("a", told("a.hor"))]));
        assert_eq!((count(&app, chat), count(&app, agent)), (0, 1), "its row moves to the agent");
        assert_eq!(app.agentic_state.calls[&chat].who(1), Some(agent));
        // Told by the chat itself.
        drop(hears(&mut app, chat, vec![told("b.hor")]));
        assert_eq!(app.agentic_state.calls.entry(chat).or_default().came(2, "read_file", &looks(2, "b.hor").says), Some(chat));
    }
}
