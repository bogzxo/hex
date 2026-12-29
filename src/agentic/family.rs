//! Chats that belong to another one, because its agent has started them for a part of its work. In words for the person they
//! are agents of that chat. Some run inside the program of their chat, which tells what they do, and the others are run by Hex
//! like any chat.

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};

use super::model::{Chat, FileChange, Fleet, Message, PermissionMode, ProviderKind, Role, title_from};

/// A chat's own agents may start agents once more, and those may not.
pub const DEEPEST: usize = 2;

/// For whom a chat works.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Helper {
    /// The chat that has started it.
    pub of: u64,
    /// What the program calls it in which it runs, the one of the chat at the top. Those without a name there are run by Hex.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inside: Option<String>,
    /// The turn of the one who has started it, which is taken back with all that it has changed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn: Option<u32>,
    /// Hex runs it, and the one who has started it hasn't heard its answer yet. After a restart nobody waits for that any more.
    #[serde(skip)]
    pub unheard: bool,
}

/// What an agent lacks that can't begin yet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lack {
    /// As many as may be work for its chat already.
    Place,
    /// The computer has too little that is free.
    Memory,
}

impl Lack {
    /// What it does, in the second line of its row.
    #[must_use]
    pub const fn says(self) -> &'static str {
        match self {
            Self::Place => "waiting for another agent to finish",
            Self::Memory => "waiting for memory",
        }
    }
}

impl Chat {
    /// Whether another chat has started it.
    #[must_use]
    pub const fn is_helper(&self) -> bool {
        self.helper.is_some()
    }

    /// Whether it runs in the program of another chat, so that it has none of its own.
    #[must_use]
    pub fn is_inside(&self) -> bool {
        self.helper.as_ref().is_some_and(|helper| helper.inside.is_some())
    }

    /// What it was to do, as the one who started it said it.
    #[must_use]
    pub fn task(&self) -> &str {
        self.messages.iter().find(|message| message.role == Role::User).map_or("", |message| message.text.as_str())
    }

    /// What it has said last, if it is over.
    #[must_use]
    pub fn answer(&self) -> Option<&str> {
        if self.is_running() {
            return None;
        }
        self.messages.iter().rev().take_while(|message| message.role != Role::User).find(|message| message.role == Role::Agent).map(|message| message.text.trim())
    }
}

/// A chat with everybody who works for it, and what all of them have changed.
#[derive(Debug, Clone)]
pub struct Whole<'a> {
    pub chat: &'a Chat,
    pub agents: Vec<&'a Chat>,
    /// Each with the chat that keeps it.
    pub changes: Vec<(u64, &'a FileChange)>,
}

impl Whole<'_> {
    /// The chat and its agents.
    pub fn ids(&self) -> impl Iterator<Item = u64> {
        std::iter::once(self.chat.id).chain(self.agents.iter().map(|agent| agent.id))
    }

    /// The files that were changed, the last one first.
    #[must_use]
    pub fn paths(&self) -> Vec<String> {
        let mut paths: Vec<String> = Vec::new();
        for (_, change) in self.changes.iter().rev() {
            if !paths.contains(&change.path) {
                paths.push(change.path.clone());
            }
        }
        paths
    }
}

/// The chats by those who have started them, for many questions at once.
#[derive(Debug, Default)]
pub struct Families<'a> {
    chats: HashMap<u64, &'a Chat>,
    below: HashMap<u64, Vec<&'a Chat>>,
}

impl<'a> Families<'a> {
    #[must_use]
    pub fn of(chats: &'a [Chat]) -> Self {
        let mut below: HashMap<u64, Vec<&Chat>> = HashMap::new();
        for chat in chats {
            if let Some(helper) = &chat.helper {
                below.entry(helper.of).or_default().push(chat);
            }
        }
        Self { chats: chats.iter().map(|chat| (chat.id, chat)).collect(), below }
    }

    /// Everybody who works for `id`, also through others. Each stands before those that it has started, in the order in which
    /// they began.
    #[must_use]
    pub fn agents(&self, id: u64) -> Vec<&'a Chat> {
        let mut found = Vec::new();
        let mut waits: Vec<&Chat> = self.below.get(&id).into_iter().flatten().rev().copied().collect();
        // A file could hold two that work for each other.
        while let Some(next) = waits.pop().filter(|_| found.len() < self.chats.len()) {
            found.push(next);
            waits.extend(self.below.get(&next.id).into_iter().flatten().rev().copied());
        }
        found
    }

    /// The chat whose program does the work of `chat`.
    fn program_of(&self, chat: &'a Chat) -> &'a Chat {
        let mut at = chat;
        // A file could hold two that work for each other.
        for _ in 0..self.chats.len() {
            match at.helper.as_ref().filter(|helper| helper.inside.is_some()).and_then(|helper| self.chats.get(&helper.of)) {
                Some(above) => at = above,
                None => break,
            }
        }
        at
    }

    #[must_use]
    pub fn whole(&self, id: u64) -> Option<Whole<'a>> {
        let chat = *self.chats.get(&id)?;
        let agents = self.agents(id);
        // What an agent changes in the program of its chat is kept there.
        let keeper = Some(self.program_of(chat)).filter(|keeper| keeper.id != id);
        let above = keeper.into_iter().flat_map(|keeper| keeper.changes.iter().map(move |change| (keeper.id, change)));
        let of_these = above.filter(|(_, change)| change.by.is_some_and(|by| by == id || agents.iter().any(|agent| agent.id == by)));
        let own = std::iter::once(chat).chain(agents.iter().copied()).flat_map(|chat| chat.changes.iter().map(move |change| (chat.id, change)));
        let changes = of_these.chain(own).collect();
        Some(Whole { chat, agents, changes })
    }

    /// The changes of a chat and of everybody who works for it.
    #[must_use]
    pub fn changes(&self, id: u64) -> Vec<&'a FileChange> {
        self.whole(id).map(|whole| whole.changes.into_iter().map(|(_, change)| change).collect()).unwrap_or_default()
    }

    /// The tokens and the money that a chat has taken with its agents. The program of a chat counts those that run in it.
    #[must_use]
    pub fn taken(&self, id: u64) -> (u64, f64) {
        let own = self.chats.get(&id).copied();
        own.into_iter().chain(self.agents(id).into_iter().filter(|agent| !agent.is_inside())).fold((0, 0.0), |(tokens, cost), chat| (tokens + chat.tokens, cost + chat.cost))
    }
}

impl Fleet {
    #[must_use]
    pub fn families(&self) -> Families<'_> {
        Families::of(&self.chats)
    }

    /// A chat for an agent that works for `of`. It is of the same kind and stands below that one, and what the person looks at stays.
    pub fn new_helper(&mut self, of: u64, inside: Option<String>, name: &str, task: &str, now_ms: u64) -> Option<u64> {
        let above = self.chat(of)?;
        let (provider, model, mode) = (above.provider, above.model.clone(), above.mode);
        let shown = self.selected;
        let id = self.new_chat(provider, now_ms);
        self.selected = shown;
        let chat = self.chat_mut(id)?;
        chat.title = if name.trim().is_empty() { title_from(task) } else { title_from(name) };
        (chat.model, chat.mode) = (model, mode);
        chat.helper = Some(Helper { of, inside, turn: None, unheard: false });
        if !task.is_empty() {
            chat.messages.push(Message { from: Some(of), ..Message::new(Role::User, task, now_ms) });
        }
        Some(id)
    }

    /// The chat that `id` works for in the end, or itself.
    #[must_use]
    pub fn top(&self, id: u64) -> u64 {
        self.line_of(id).last().copied().unwrap_or(id)
    }

    /// The chat itself and all those above it, up to the one that nobody has started.
    #[must_use]
    pub fn line_of(&self, id: u64) -> Vec<u64> {
        let mut line = vec![id];
        while let Some(helper) = line.last().and_then(|last| self.chat(*last)).and_then(|chat| chat.helper.as_ref()) {
            // A file could hold two that work for each other.
            if line.contains(&helper.of) {
                break;
            }
            line.push(helper.of);
        }
        line
    }

    /// How many chats stand above `id`.
    #[must_use]
    pub fn depth(&self, id: u64) -> usize {
        self.line_of(id).len() - 1
    }

    /// The chat whose program does the work of `id`: itself, or the next one above for an agent that runs in there.
    #[must_use]
    pub fn program_of(&self, id: u64) -> u64 {
        let line = self.line_of(id);
        line.iter().copied().find(|above| self.chat(*above).is_some_and(|chat| !chat.is_inside())).unwrap_or(id)
    }

    /// Everybody who works for `id`.
    #[must_use]
    pub fn agents_of(&self, id: u64) -> Vec<u64> {
        self.families().agents(id).into_iter().map(|chat| chat.id).collect()
    }

    /// The chat of an agent that the program of `chat` calls `name`.
    #[must_use]
    pub fn inside(&self, chat: u64, name: &str) -> Option<u64> {
        let is_it = |other: &&Chat| other.helper.as_ref().is_some_and(|helper| helper.inside.as_deref() == Some(name));
        // The last one first: a program may use its names again when it was started anew.
        self.chats.iter().rev().filter(is_it).map(|other| other.id).find(|id| self.program_of(*id) == chat)
    }

    /// Puts chats back that were taken out, each where it was.
    pub fn put_back(&mut self, chats: Vec<Chat>) {
        self.chats.extend(chats);
        self.chats.sort_by_key(|chat| chat.id);
        // The one that they worked for may be gone by now.
        let known: HashSet<u64> = self.chats.iter().map(|chat| chat.id).collect();
        self.chats.retain(|chat| chat.helper.as_ref().is_none_or(|helper| known.contains(&helper.of)));
    }

    /// Lets a chat do what `mode` says, and its agents no more than that.
    pub fn set_mode(&mut self, id: u64, mode: PermissionMode) {
        let agents = self.agents_of(id);
        for chat in self.chats.iter_mut().filter(|chat| chat.id == id || agents.contains(&chat.id)) {
            chat.mode = mode_for(mode, chat.provider);
        }
    }
}

/// The mode for an agent of a chat that has `mode`. One whose maker has no model for it asks the person instead.
#[must_use]
pub fn mode_for(mode: PermissionMode, provider: ProviderKind) -> PermissionMode {
    if mode.is_for(provider) { mode } else { PermissionMode::Auto }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agentic::model::ChatState;

    /// A chat with two agents, of which the first has one of its own, and a chat beside it.
    fn four() -> (Fleet, [u64; 5]) {
        let mut fleet = Fleet::default();
        let chat = fleet.new_chat(ProviderKind::ClaudeCode, 1);
        fleet.chat_mut(chat).unwrap().title = "The gate".into();
        let other = fleet.new_chat(ProviderKind::Codex, 2);
        let first = fleet.new_helper(chat, Some("a1".into()), "Where it is set", "Find the place.", 3).unwrap();
        let second = fleet.new_helper(chat, None, "", "Write a test for the gate.\nLeave the rest alone.", 4).unwrap();
        let below = fleet.new_helper(first, Some("a2".into()), "The other doors", "Look at them.", 5).unwrap();
        (fleet, [chat, other, first, second, below])
    }

    #[test]
    fn agents_stand_below_the_chat_that_started_them() {
        let (mut fleet, [chat, other, first, second, below]) = four();
        assert_eq!(fleet.selected, Some(other), "what the person looks at stays");
        assert_eq!(fleet.agents_of(chat), [first, below, second]);
        assert_eq!([chat, first, below, second].map(|id| (fleet.top(id), fleet.depth(id))), [(chat, 0), (chat, 1), (chat, 2), (chat, 1)]);
        assert_eq!(fleet.chat(second).unwrap().title, "Write a test for the gate.");
        assert_eq!(fleet.chat(second).unwrap().task(), "Write a test for the gate.\nLeave the rest alone.");
        assert_eq!((fleet.inside(chat, "a2"), fleet.inside(chat, "a1"), fleet.inside(other, "a1")), (Some(below), Some(first), None));
        assert_eq!([chat, below, second].map(|id| fleet.program_of(id)), [chat, chat, second]);
        assert_eq!(fleet.line_of(below), [below, first, chat]);

        // The one that began last comes first, and each brings those along that work for it.
        let shown = |fleet: &Fleet| fleet.visible().iter().map(|chat| chat.id).collect::<Vec<_>>();
        assert_eq!(shown(&fleet), [chat, first, below, second, other]);
        fleet.chat_mut(other).unwrap().messages.push(Message::new(Role::User, "And the lamp?", 9));
        assert_eq!(shown(&fleet), [other, chat, first, below, second]);
        fleet.chat_mut(below).unwrap().state = ChatState::Waiting;
        assert_eq!(shown(&fleet), [chat, first, below, second, other], "one that needs the person takes them all to the front");
        assert_eq!(fleet.next_needing_me(), Some(below));
        assert_eq!(fleet.step(1), Some(chat), "from one chat to the next, not through the agents");
    }

    #[test]
    fn what_is_found_in_an_agent_shows_whom_it_works_for() {
        let (mut fleet, [chat, _, first, second, below]) = four();
        let mut found = |filter: &str| {
            fleet.filter = filter.to_owned();
            fleet.visible().iter().map(|chat| chat.id).collect::<Vec<_>>()
        };
        assert_eq!(found("other doors"), [chat, first, below]);
        assert_eq!(found("leave the rest"), [chat, second]);
        assert_eq!(found("the gate"), [chat, second]);
        assert_eq!(found("nowhere"), [0_u64; 0]);
    }

    #[test]
    fn a_chat_that_goes_takes_its_agents_along() {
        let (mut fleet, [chat, other, first, second, below]) = four();
        fleet.selected = Some(below);
        fleet.remove(first);
        assert_eq!(fleet.selected, Some(chat), "whoever looked at it is with the one it worked for");
        assert_eq!(fleet.agents_of(chat), [second]);
        fleet.selected = Some(second);
        fleet.remove(chat);
        assert_eq!((fleet.selected, fleet.chats.len()), (Some(other), 1));
    }

    #[test]
    fn what_was_taken_out_comes_back_to_its_place() {
        let (mut fleet, [chat, _, first, second, below]) = four();
        let before = fleet.chats.clone();
        let order = |chats: &[Chat]| chats.iter().map(|chat| chat.id).collect::<Vec<_>>();
        let gone: Vec<Chat> = before.iter().filter(|other| [chat, first, second, below].contains(&other.id)).cloned().collect();
        fleet.remove(chat);
        fleet.put_back(gone);
        assert_eq!(order(&fleet.chats), order(&before));
        // An agent whose chat went for good meanwhile has no place any more.
        let alone = vec![fleet.chat(first).unwrap().clone()];
        fleet.remove(chat);
        fleet.put_back(alone);
        assert_eq!(fleet.chats.len(), 1);
    }

    #[test]
    fn an_agent_may_never_do_more_than_its_chat() {
        let (mut fleet, [chat, other, first, second, below]) = four();
        fleet.chat_mut(second).unwrap().provider = ProviderKind::Antigravity;
        for mode in PermissionMode::ALL {
            fleet.set_mode(chat, mode);
            let modes = [first, below, second].map(|id| fleet.chat(id).unwrap().mode);
            let asks = if mode == PermissionMode::Judged { PermissionMode::Auto } else { mode };
            assert_eq!(modes, [mode, mode, asks]);
        }
        assert_eq!(fleet.chat(other).unwrap().mode, PermissionMode::Auto);
        assert_eq!(fleet.new_helper(chat, None, "Another", "", 6).and_then(|id| fleet.chat(id)).unwrap().mode, PermissionMode::Bypass);
    }

    #[test]
    fn a_program_counts_the_tokens_of_the_agents_that_run_in_it() {
        let (mut fleet, [chat, _, first, second, _]) = four();
        for (id, tokens, cost) in [(chat, 1000, 0.5), (first, 400, 0.0), (second, 70, 0.25)] {
            let chat = fleet.chat_mut(id).unwrap();
            (chat.tokens, chat.cost) = (tokens, cost);
        }
        assert_eq!(fleet.families().taken(chat), (1070, 0.75));
        assert_eq!(fleet.families().taken(second), (70, 0.25));
    }

    /// The tree is as it was after Hex was started again. Whoever was at work isn't any more, and nobody stands at the top who
    /// doesn't belong there.
    #[test]
    fn the_families_are_still_there_after_a_restart() {
        let (mut fleet, [chat, other, first, second, below]) = four();
        fleet.chat_mut(first).unwrap().state = ChatState::Working;
        fleet.chat_mut(below).unwrap().state = ChatState::Waiting;
        let kept = serde_json::to_string(&fleet.chats).expect("JSON");
        let mut chats: Vec<Chat> = serde_json::from_str(&kept).expect("the chats");
        let mut again = Fleet::default();
        again.restore(chats.clone(), Some(below));
        assert_eq!((again.agents_of(chat), again.selected), (vec![first, below, second], Some(below)));
        assert!([first, below].iter().all(|id| again.chat(*id).unwrap().state == ChatState::Stopped));

        chats.retain(|kept| kept.id != chat);
        chats.iter_mut().find(|chat| chat.id == second).unwrap().helper = Some(Helper { of: second, inside: None, turn: None, unheard: false });
        again.restore(chats, Some(first));
        assert_eq!((again.chats.iter().map(|chat| chat.id).collect::<Vec<_>>(), again.selected), (vec![other], Some(other)));
    }

    #[test]
    fn the_answer_of_an_agent_is_what_it_said_last_when_it_is_over() {
        let (mut fleet, [_, _, first, ..]) = four();
        let chat = fleet.chat_mut(first).unwrap();
        chat.messages.push(Message::new(Role::Agent, "I look.", 6));
        chat.messages.push(Message::new(Role::Tool, "Read Gate.hor", 7));
        chat.messages.push(Message::new(Role::Agent, "Line 59.", 8));
        chat.state = ChatState::Working;
        assert_eq!(chat.answer(), None);
        chat.state = ChatState::Done;
        assert_eq!(chat.answer(), Some("Line 59."));
        chat.messages.push(Message::new(Role::User, "And where else?", 9));
        assert_eq!(chat.answer(), None, "that was the answer to something else");
    }
}
