//! Agents that Hex runs for a chat, each with a program of its own: what starts them, who hears their answers, and what the person
//! does with an agent or a chat in the list, one or several at once.

use super::*;
use crate::agentic::changed::count;
use crate::agentic::family::{DEEPEST, mode_for};
use crate::app::HexApp;
use crate::app::agent_tools::Caller;
use crate::words::{counted, joined};

/// Brings back what was deleted last.
pub(super) const BRING_BACK: &str = "agentic.bring_back";
/// So many agents may be started in one turn, those included that are over. More than that is a mistake and costs a lot.
const MOST_IN_A_TURN: usize = 32;
/// Letters of an answer that the one hears who has started the agent. The rest stands in its chat.
const MOST_OF_ANSWER: usize = 16_000;

/// The agent that somebody wants.
#[derive(Debug, Clone, Default)]
pub(in crate::app) struct Wanted {
    pub(in crate::app) task: String,
    pub(in crate::app) name: String,
    /// What does its work. Without it the same as for the one who starts it.
    pub(in crate::app) program: Option<ProviderKind>,
    pub(in crate::app) model: String,
}

/// Why there is no agent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::app) enum NoAgent {
    /// As many as may be are at work.
    Full,
    Because(String),
}

/// Chats that were taken out of the list and can still come back.
pub(super) struct Removed {
    chats: Vec<Chat>,
    selected: Option<u64>,
}

impl Removed {
    pub(super) fn has(&self, id: u64) -> bool {
        self.chats.iter().any(|chat| chat.id == id)
    }
}

impl HexApp {
    /// How many agents work for a chat at once.
    pub(super) fn agentic_most_agents(&self) -> usize {
        usize::try_from(self.settings.borrow().agents_at_once).unwrap_or(1).max(1)
    }

    /// Whether a chat or an agent is still at work, or Hex still looks at what it has changed.
    pub(in crate::app) fn agentic_is_at_work(&self, id: u64) -> bool {
        let state = &self.agentic_state;
        state.fleet.chat(id).is_some_and(Chat::is_running) || state.turns.contains_key(&id) || state.honest.settling.contains_key(&id)
    }

    /// How many chats need the person, and in how many others somebody works. Agents count for their chat.
    pub(in crate::app) fn agentic_count(&self) -> [usize; 2] {
        let fleet = &self.agentic_state.fleet;
        let of = |state: ChatState| fleet.chats.iter().filter(move |chat| chat.state == state).map(|chat| fleet.top(chat.id)).collect::<HashSet<_>>();
        let needs = of(ChatState::Waiting);
        [needs.len(), of(ChatState::Working).difference(&needs).count()]
    }

    // -- starting ------------------------------------------------------------------------

    /// Starts an agent that works for `of`, on this side of all limits. `hears` when its answer goes there, and not only to the person.
    pub(in crate::app) fn agentic_start_agent(&mut self, of: u64, wanted: Wanted, hears: bool) -> Result<u64, NoAgent> {
        let because = |why: &str| Err(NoAgent::Because(why.to_owned()));
        let task = wanted.task.trim();
        if task.is_empty() {
            return because("An agent needs a task. It knows nothing but that.");
        }
        let state = &self.agentic_state;
        let fleet = &state.fleet;
        let Some(above) = fleet.chat(of) else { return because("The chat is gone.") };
        if fleet.depth(of) >= DEEPEST {
            return because("You work for an agent yourself, so you can't start others. Do it yourself, or say in your answer what is left.");
        }
        let provider = wanted.program.unwrap_or(above.provider);
        let missing = state.providers.iter().find(|info| info.kind == provider).and_then(|info| if let ProviderStatus::Missing(why) = &info.status { Some(why.clone()) } else { None });
        if let Some(why) = missing {
            let ready: Vec<String> = state.providers.iter().filter(|info| info.status.is_ready()).map(|info| info.kind.id().to_owned()).collect();
            return Err(NoAgent::Because(format!("{why} These are ready: {}.", joined(&ready, "and"))));
        }
        if provider != ProviderKind::Local && !self.tools.is_workspace_trusted() {
            return because("This folder isn't trusted, so only the local model may work in it. The person can trust it in Hex.");
        }
        let model = match wanted.model.trim() {
            "" if provider == above.provider => above.model.clone(),
            asked => asked.to_owned(),
        };
        let known = self.agentic_model_options(provider);
        if !model.is_empty() && model != above.model && !known.is_empty() && !known.iter().any(|(value, _)| *value == model) {
            let names: Vec<String> = known.iter().filter(|(value, _)| !value.is_empty()).map(|(value, _)| value.clone()).collect();
            return Err(NoAgent::Because(format!("{} has no model {model}. It has {}.", provider.title(), joined(&names, "and"))));
        }
        let program = fleet.program_of(of);
        let turn = state.honest.journals.get(&program).map(|journal| journal.number);
        let family = fleet.agents_of(fleet.top(of));
        let of_turn = |id: &&u64| turn.is_some() && fleet.chat(**id).and_then(|chat| chat.helper.as_ref()).is_some_and(|helper| helper.turn == turn && fleet.program_of(helper.of) == program);
        if family.iter().filter(of_turn).count() >= MOST_IN_A_TURN {
            return Err(NoAgent::Because(format!("{MOST_IN_A_TURN} agents were started in this turn already. Do the rest yourself.")));
        }
        if family.iter().filter(|id| fleet.chat(**id).is_some_and(Chat::is_running)).count() >= self.agentic_most_agents() {
            return Err(NoAgent::Full);
        }

        let now = clock_ms();
        let mode = above.mode;
        let task = task.to_owned();
        let Some(id) = self.agentic_state.fleet.new_helper(of, None, &wanted.name, "", now) else { return because("The chat is gone.") };
        if let Some(chat) = self.agentic_state.fleet.chat_mut(id) {
            if wanted.name.trim().is_empty() {
                chat.title = title_from(&task);
            }
            (chat.provider, chat.model, chat.mode) = (provider, model, mode_for(mode, provider));
            if let Some(helper) = &mut chat.helper {
                (helper.turn, helper.unheard) = (turn, hears);
            }
        }
        self.agentic_send_to(id, task);
        if !self.agentic_state.turns.contains_key(&id) {
            // What stands in the way is in its chat, which nobody needs.
            let why = self.agentic_state.fleet.chat(id).and_then(|chat| chat.messages.iter().rev().find(|message| message.error)).map(|message| message.text.clone());
            self.agentic_close(id);
            self.agentic_forget_kept(id);
            return Err(NoAgent::Because(why.unwrap_or_else(|| "It couldn't be started. The person sees why in Hex.".to_owned())));
        }
        if hears {
            self.agentic_said_by(id, of);
        }
        let title = self.agentic_state.fleet.chat(id).map(|chat| chat.title.clone()).unwrap_or_default();
        if let Some(above) = self.agentic_state.fleet.chat_mut(of) {
            above.messages.push(Message::of_agent(id, &title, now));
        }
        self.agentic_state.dirty = true;
        self.agentic_save_chats();
        Ok(id)
    }

    /// The last message to `id` is from another chat and not from the person.
    fn agentic_said_by(&mut self, id: u64, from: u64) {
        let chat = self.agentic_state.fleet.chat_mut(id);
        if let Some(message) = chat.and_then(|chat| chat.messages.iter_mut().rev().find(|message| message.role == Role::User)) {
            message.from = Some(from);
        }
    }

    // -- for the one who has started them ------------------------------------------------

    /// The agents of `chat` with these numbers, or all of them. An error names one that isn't there.
    pub(in crate::app) fn agentic_agents(&self, chat: u64, numbers: &[u64]) -> Result<Vec<u64>, String> {
        let all = self.agentic_state.fleet.agents_of(chat);
        if numbers.is_empty() {
            return Ok(all);
        }
        match numbers.iter().find(|number| !all.contains(number)) {
            Some(other) if all.is_empty() => Err(format!("There is no agent {other}. You have started none.")),
            Some(other) => {
                let known: Vec<String> = all.iter().map(u64::to_string).collect();
                Err(format!("There is no agent {other}. Yours are {}.", joined(&known, "and")))
            }
            None => Ok(numbers.to_vec()),
        }
    }

    /// Which chat or agent makes a call.
    pub(in crate::app) fn agentic_caller(&self, who: Caller) -> Option<u64> {
        let chat = who.chat?;
        Some(self.agentic_state.calls.get(&chat).and_then(|calls| calls.who(who.call)).unwrap_or(chat))
    }

    /// Those of `agents` that are at work.
    pub(in crate::app) fn agentic_agents_at_work(&self, agents: &[u64]) -> Vec<u64> {
        agents.iter().copied().filter(|id| self.agentic_is_at_work(*id)).collect()
    }

    /// What an agent has done and said, for the one who has started it, who has heard it with that if it is over.
    pub(in crate::app) fn agentic_agent_says(&mut self, id: u64, whole: bool) -> String {
        let is_at_work = self.agentic_is_at_work(id);
        let asks = self.agent_tools_wants(id);
        let families = self.agentic_state.fleet.families();
        let Some(its) = families.whole(id) else { return format!("Agent {id} is gone.") };
        let chat = its.chat;
        let how = match chat.state {
            _ if is_at_work && chat.state == ChatState::Waiting => format!("waits for the person, it {}", asks.unwrap_or_else(|| "has a question".to_owned())),
            _ if is_at_work => format!("is at work: {}", rows::note(&its, None).replace('`', "")),
            ChatState::Failed => "failed".to_owned(),
            ChatState::Stopped => "was stopped".to_owned(),
            _ => "is done".to_owned(),
        };
        let mut says = format!("Agent {id}, \u{201c}{}\u{201d}, {}, {how}", chat.title, chat.provider.id());
        let worked = rows::worked(chat, clock_ms());
        if worked > 0 {
            let _ = write!(says, ", {}", rows::took(worked));
        }
        let changed: Vec<String> = its.paths().iter().map(|path| {
            let [_, added, removed] = count(its.changes.iter().map(|(_, change)| *change).filter(|change| change.path == *path));
            format!("{path} +{added} -{removed}")
        }).collect();
        if !changed.is_empty() {
            let _ = write!(says, ", changed {}", joined(&changed, "and"));
        }
        let error = || chat.messages.iter().rev().find(|message| message.error).map(|message| message.text.as_str());
        let answer = if chat.state == ChatState::Failed { error() } else { chat.answer() };
        if let Some(answer) = answer.map(str::trim).filter(|answer| whole && !answer.is_empty()) {
            let shown: String = answer.chars().take(MOST_OF_ANSWER).collect();
            let _ = write!(says, ":\n{shown}");
            if shown.len() < answer.len() {
                says.push_str("\n... the rest stands in its chat. Ask it for what is missing.");
            }
        } else {
            says.push('.');
        }
        if whole && !is_at_work
            && let Some(helper) = self.agentic_state.fleet.chat_mut(id).and_then(|chat| chat.helper.as_mut())
        {
            helper.unheard = false;
        }
        says
    }

    /// Says something to an agent for the one who has started it.
    pub(in crate::app) fn agentic_tell_agent(&mut self, from: u64, id: u64, text: &str) -> Result<(), String> {
        let Some(chat) = self.agentic_state.fleet.chat(id) else { return Err(format!("There is no agent {id}.")) };
        if chat.is_inside() {
            return Err(format!("Agent {id} runs in your own program. Write to it with what your program has for that."));
        }
        let before = chat.messages.len();
        let was_at_work = self.agentic_state.turns.contains_key(&id);
        self.agentic_send_to(id, text.to_owned());
        let is_heard = self.agentic_state.fleet.chat(id).is_some_and(|chat| chat.messages.len() > before) && self.agentic_state.turns.contains_key(&id);
        if !is_heard {
            return Err(if was_at_work { "It can't hear this now. Wait until it is done.".to_owned() } else { "It couldn't be started again. The person sees why in Hex.".to_owned() });
        }
        self.agentic_said_by(id, from);
        if let Some(helper) = self.agentic_state.fleet.chat_mut(id).and_then(|chat| chat.helper.as_mut()) {
            helper.unheard = true;
        }
        Ok(())
    }

    /// Stops agents, for the one who has started them.
    pub(in crate::app) fn agentic_stop_agents(&mut self, ids: &[u64]) {
        for id in ids {
            if self.agentic_state.fleet.chat(*id).is_some_and(Chat::is_running) {
                self.agentic_stop(*id);
            }
        }
    }

    /// Once a frame: a chat whose turn ended while its agents were still at work hears what they say once all of them are done. After a
    /// stop or a failure it doesn't, because then the person says how it goes on.
    pub(super) fn agentic_poll_agents(&mut self) {
        let fleet = &self.agentic_state.fleet;
        let mut waits: Vec<(u64, Vec<u64>)> = Vec::new();
        for agent in &fleet.chats {
            let Some(helper) = agent.helper.as_ref().filter(|helper| helper.unheard) else { continue };
            let chat = fleet.program_of(helper.of);
            match waits.iter_mut().find(|(of, _)| *of == chat) {
                Some((_, agents)) => agents.push(agent.id),
                None => waits.push((chat, vec![agent.id])),
            }
        }
        for (chat, agents) in waits {
            let is_ready = self.agentic_state.fleet.chat(chat).is_some_and(|chat| chat.state == ChatState::Done);
            if !is_ready || self.agentic_is_at_work(chat) || agents.iter().any(|agent| self.agentic_is_at_work(*agent)) {
                continue;
            }
            let has_news = agents.iter().any(|id| self.agentic_state.fleet.chat(*id).is_some_and(|agent| agent.state != ChatState::Stopped));
            let said: Vec<String> = agents.iter().map(|agent| self.agentic_agent_says(*agent, true)).collect();
            if has_news {
                let begin = if agents.len() == 1 { "Your agent is done" } else { "Your agents are done" };
                self.agentic_send_to(chat, format!("{begin}.\n\n{}", said.join("\n\n")));
                self.agentic_said_by(chat, agents[0]);
            }
        }
    }

    // -- for the person ------------------------------------------------------------------

    pub(super) fn agentic_copy_task(&mut self, id: u64) {
        if let Some(task) = self.agentic_state.fleet.chat(id).map(|chat| chat.task().to_owned()) {
            self.agentic_state.clipboard.push(task);
            self.set_status("Copied the task", false);
        }
    }

    /// Another agent gets the task of this one. Its answer is for the person.
    pub(in crate::app) fn agentic_try_again(&mut self, id: u64) {
        let fleet = &self.agentic_state.fleet;
        let Some((chat, of)) = fleet.chat(id).and_then(|chat| Some((chat, chat.helper.as_ref()?.of))) else { return };
        let wanted = Wanted { task: chat.task().to_owned(), name: chat.title.clone(), program: Some(chat.provider), model: chat.model.clone() };
        let was_shown = fleet.selected == Some(id);
        match self.agentic_start_agent(of, wanted, false) {
            Ok(new) if was_shown => self.agentic_select(new),
            Ok(_) => {}
            Err(NoAgent::Full) => {
                let most = self.agentic_most_agents();
                self.set_status(format!("{} for this chat already. Stop one, or wait.", if most == 1 { "An agent works".to_owned() } else { format!("{most} agents work") }), true);
            }
            Err(NoAgent::Because(why)) => self.set_status(why, true),
        }
    }

    pub(super) fn agentic_copy_answers(&mut self, ids: &[u64]) {
        let fleet = &self.agentic_state.fleet;
        let answers: Vec<(&str, &str)> = ids.iter().filter_map(|id| fleet.chat(*id)).filter_map(|chat| Some((chat.title.as_str(), chat.answer()?))).collect();
        let text = match answers[..] {
            [] => return self.set_status("There is no answer yet", true),
            [(_, answer)] => answer.to_owned(),
            _ => answers.iter().map(|(title, answer)| format!("# {title}\n\n{answer}\n")).collect::<Vec<_>>().join("\n"),
        };
        let many = answers.len();
        self.agentic_state.clipboard.push(text);
        self.set_status(if many == 1 { "Copied the answer".to_owned() } else { format!("Copied {}", counted(many, "answer")) }, false);
    }

    /// Takes chats and agents out of the list with everybody who works for them. The last ones can be brought back. An agent that is
    /// at work stays.
    pub(in crate::app) fn agentic_delete(&mut self, ids: &[u64]) {
        let fleet = &self.agentic_state.fleet;
        let family = |id: u64| std::iter::once(id).chain(fleet.agents_of(id)).collect::<Vec<u64>>();
        let is_busy = |id: &u64| fleet.chat(*id).is_some_and(Chat::is_helper) && family(*id).iter().any(|id| fleet.chat(*id).is_some_and(Chat::is_running));
        if let Some(busy) = ids.iter().find(|id| is_busy(id)).and_then(|id| fleet.chat(*id)) {
            let why = format!("\u{201c}{}\u{201d} is at work. Stop it first.", busy.title);
            return self.set_status(why, true);
        }
        // Whoever works for another one goes with that one.
        let tops: Vec<u64> = ids.iter().copied().filter(|id| fleet.chat(*id).is_some() && !fleet.line_of(*id)[1..].iter().any(|above| ids.contains(above))).collect();
        let Some(first) = tops.first().and_then(|id| fleet.chat(*id)) else { return };
        let gone: HashSet<u64> = tops.iter().flat_map(|id| family(*id)).collect();
        let agents = gone.len() - tops.len();
        let says = match (tops.len(), first.is_helper()) {
            (1, true) => format!("\u{201c}{}\u{201d} was taken out of the list", first.title),
            (1, false) if agents > 0 => format!("\u{201c}{}\u{201d} and {} were deleted", rows::named(first), if agents == 1 { "its agent".to_owned() } else { format!("its {agents} agents") }),
            (1, false) => format!("\u{201c}{}\u{201d} was deleted", rows::named(first)),
            (many, true) => format!("{} were taken out of the list", counted(many, "agent")),
            (many, false) => format!("{} were deleted", counted(many, "chat")),
        };
        // An empty one is made again with one press.
        let is_worth_it = fleet.chats.iter().any(|chat| gone.contains(&chat.id) && !chat.messages.is_empty());
        let now = clock_ms();
        let mut chats: Vec<Chat> = fleet.chats.iter().filter(|chat| gone.contains(&chat.id)).cloned().collect();
        for chat in &mut chats {
            chat.turn_ends(now);
            if chat.is_running() {
                chat.state = ChatState::Stopped;
            }
        }
        let selected = fleet.selected;
        for id in tops {
            self.agentic_close(id);
        }
        if !is_worth_it {
            return gone.into_iter().for_each(|id| self.agentic_forget_kept(id));
        }
        self.agentic_forget_removed();
        self.agentic_state.removed = Some(Removed { chats, selected });
        let label = if gone.len() == 1 { "Bring It Back" } else { "Bring Them Back" };
        self.shell_notify(NoticeSeverity::Info, says, vec![NoticeAction::new(label, AppAction::RunCommand(BRING_BACK.to_owned()))]);
    }

    /// Puts the chats back that were deleted last.
    pub(super) fn agentic_bring_back(&mut self) {
        let Some(Removed { chats, selected }) = self.agentic_state.removed.take() else {
            return self.set_status("No chat was deleted since Hex was started", false);
        };
        let fleet = &mut self.agentic_state.fleet;
        fleet.put_back(chats);
        fleet.selected = selected.filter(|id| fleet.chat(*id).is_some()).or(fleet.selected);
        self.agentic_state.dirty = true;
        self.agentic_save_chats();
    }

    /// From now on what was deleted last is gone for good, with what its turns have changed.
    pub(super) fn agentic_forget_removed(&mut self) {
        if let Some(removed) = self.agentic_state.removed.take() {
            removed.chats.iter().for_each(|chat| self.agentic_forget_kept(chat.id));
            self.agentic_forget_temps(removed.chats.iter().map(|chat| chat.id));
        }
    }

    /// Forgets what the turns of a chat have changed, so that they can't be taken back any more.
    pub(super) fn agentic_forget_kept(&self, id: u64) {
        if let Some(store) = undo_store() {
            store.forget(id);
        }
    }
}
