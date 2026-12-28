//! Agents that can't begin yet. As many as may be work for their chat already, or the computer has too little free memory for one
//! more program. They stand in the list from the start, say what they wait for, and begin by themselves in the order in which they
//! were started.

use sysinfo::System;

use super::*;
use crate::agentic::family::Lack;
use crate::app::HexApp;

const MB: u64 = 1 << 20;
/// So much stays free on the computer, whatever the agents take.
const STAYS_FREE: u64 = 2048 * MB;
/// A program that has just begun hasn't taken its memory yet, so it is counted beside what is in use for so long.
const TAKES_MS: u64 = 10_000;
/// How often it is looked how much memory is free.
const LOOKS_MS: u64 = 1_000;
/// After so long without enough memory an agent fails, if nobody else is at work who would give some back.
const PATIENCE_MS: u64 = 120_000;

/// What one more agent takes with everything that its program starts for itself. In 40 real tasks on Windows that was 380 to 400 MB
/// for Claude Code, 580 to 740 MB for Codex and 200 to 270 MB for Antigravity, without what their commands took.
const fn needs(provider: ProviderKind) -> u64 {
    match provider {
        // The model is in the memory once, for everybody.
        ProviderKind::Local => 0,
        ProviderKind::ClaudeCode => 400 * MB,
        ProviderKind::Antigravity => 250 * MB,
        ProviderKind::Codex => 700 * MB,
    }
}

/// The agents that wait, and what is known of the memory.
#[derive(Default)]
pub(in crate::app) struct Waits {
    line: Vec<Waiting>,
    /// When programs began that may still take more, and how much each is counted with.
    began: Vec<(u64, u64)>,
    system: Option<System>,
    /// When it was looked last, and what was free.
    looked: Option<(u64, u64)>,
    /// When a program was ended last to make room.
    made_room_ms: Option<u64>,
    /// What a test says is free.
    #[cfg(test)]
    pub(in crate::app) free: Option<u64>,
}

struct Waiting {
    id: u64,
    /// Since when only memory is missing and nobody works who could give some back.
    alone_since: Option<u64>,
}

impl Waits {
    /// How much one more program can have at the time `now`, with what those have that began a moment ago.
    fn free(&mut self, now: u64) -> u64 {
        self.began.retain(|(at, _)| now.saturating_sub(*at) < TAKES_MS);
        let begun: u64 = self.began.iter().map(|(_, takes)| takes).sum();
        let free = match self.looked {
            Some((at, free)) if now.saturating_sub(at) < LOOKS_MS => free,
            _ => {
                let free = self.look();
                self.looked = Some((now, free));
                free
            }
        };
        free.saturating_sub(begun + STAYS_FREE)
    }

    /// Nobody waits any more.
    pub(super) fn clear(&mut self) {
        self.line.clear();
    }

    #[cfg(test)]
    pub(in crate::app) fn forget_test(&mut self) {
        self.began.clear();
        self.looked = None;
    }

    fn look(&mut self) -> u64 {
        #[cfg(test)]
        if let Some(free) = self.free {
            return free;
        }
        if self.system.is_none() {
            self.system = System::new().ok();
        }
        // Where the computer doesn't say it, memory holds nobody up.
        let Some(system) = &mut self.system else { return u64::MAX };
        system.refresh_memory();
        let free = system.available_memory();
        // Windows promises memory to programs before they use it and gives out no more than it can keep. What is left of that can be
        // less than what is free. As long as nothing is promised beyond the memory itself the number says nothing.
        if cfg!(windows) && system.used_swap() > 0 { free.min(system.free_swap()) } else { free }
    }
}

/// `1.3 GB`.
fn gigabytes(bytes: u64) -> String {
    format!("{:.1} GB", bytes as f64 / (1024 * MB) as f64)
}

impl HexApp {
    /// What an agent lacks that is to begin now.
    fn agentic_lacks(&mut self, id: u64) -> Option<Lack> {
        let most = self.agentic_most_agents();
        let now = self.now_ms();
        let state = &mut self.agentic_state;
        let provider = state.fleet.chat(id)?.provider;
        let families = state.fleet.families();
        let others = families.agents(state.fleet.top(id));
        // One that does nothing until its own agents are done leaves its place to them, or they would wait for each other.
        let is_at_work = |other: &&&Chat| other.id != id && other.is_running() && other.lacks.is_none() && !families.whole(other.id).is_some_and(|whole| rows::waits_for(&whole));
        if others.iter().filter(is_at_work).count() >= most {
            return Some(Lack::Place);
        }
        (needs(provider) > state.waits.free(now)).then_some(Lack::Memory)
    }

    /// Lets an agent begin, or puts it in the line of those that wait. An error says why it can't begin at all.
    pub(super) fn agentic_begin_or_wait(&mut self, id: u64) -> Result<(), String> {
        match self.agentic_lacks(id) {
            None => self.agentic_begin(id),
            lacks => {
                if let Some(chat) = self.agentic_state.fleet.chat_mut(id) {
                    (chat.lacks, chat.state) = (lacks, ChatState::Working);
                }
                self.agentic_state.waits.line.push(Waiting { id, alone_since: None });
                Ok(())
            }
        }
    }

    /// Gives an agent its task, and what was said to it while it waited.
    fn agentic_begin(&mut self, id: u64) -> Result<(), String> {
        let is_trusted = self.tools.is_workspace_trusted();
        let now = self.now_ms();
        let Some(chat) = self.agentic_state.fleet.chat_mut(id) else { return Err("The chat is gone.".to_owned()) };
        let provider = chat.provider;
        (chat.lacks, chat.state) = (None, ChatState::Idle);
        if provider != ProviderKind::Local && !is_trusted {
            return Err("This folder isn't trusted any more, so only the local model may work in it.".to_owned());
        }
        let said = std::mem::take(&mut chat.messages);
        for message in &said {
            let before = self.agentic_state.fleet.chat(id).map_or(0, |chat| chat.messages.len());
            self.agentic_send_to(id, message.text.clone());
            if !self.agentic_state.turns.contains_key(&id) {
                break;
            }
            if let Some(from) = message.from.filter(|_| self.agentic_state.fleet.chat(id).is_some_and(|chat| chat.messages.len() > before)) {
                self.agentic_said_by(id, from);
            }
        }
        if self.agentic_state.turns.contains_key(&id) {
            self.agentic_state.waits.began.push((now, needs(provider)));
            return Ok(());
        }
        let Some(chat) = self.agentic_state.fleet.chat_mut(id) else { return Err("The chat is gone.".to_owned()) };
        // What stands in the way was written into its chat, where the task belongs before it.
        let why = chat.messages.iter().rev().find(|message| message.error).map(|message| message.text.clone());
        chat.messages = said;
        Err(why.unwrap_or_else(|| "It couldn't be started. The person sees why in Hex.".to_owned()))
    }

    /// An agent that waited will never begin. Whoever has started it hears that as it would hear an answer.
    fn agentic_never_begins(&mut self, id: u64, why: String) {
        if let Some(chat) = self.agentic_state.fleet.chat_mut(id) {
            (chat.lacks, chat.state) = (None, ChatState::Failed);
            chat.messages.push(Message { error: true, ..Message::new(Role::Notice, why, clock_ms()) });
        }
        self.agentic_state.dirty = true;
        self.agentic_save_chats();
    }

    /// Once a frame: those begin for whom there is a place and enough memory by now. Says whether somebody still waits.
    pub(super) fn agentic_poll_waits(&mut self) -> bool {
        if self.agentic_state.waits.line.is_empty() {
            return false;
        }
        let now = self.now_ms();
        for mut waiting in std::mem::take(&mut self.agentic_state.waits.line) {
            let id = waiting.id;
            // Somebody has stopped it, or its chat is gone.
            let Some(before) = self.agentic_state.fleet.chat(id).and_then(|chat| chat.lacks) else { continue };
            let Some(lacks) = self.agentic_lacks(id) else {
                match self.agentic_begin(id) {
                    Ok(()) => self.agentic_save_chats(),
                    Err(why) => self.agentic_never_begins(id, why),
                }
                self.agentic_state.dirty = true;
                continue;
            };
            if lacks != before
                && let Some(chat) = self.agentic_state.fleet.chat_mut(id)
            {
                chat.lacks = Some(lacks);
                self.agentic_state.dirty = true;
            }
            let is_alone = lacks == Lack::Memory && !self.agentic_somebody_gives_back();
            waiting.alone_since = is_alone.then(|| waiting.alone_since.unwrap_or(now));
            if waiting.alone_since.is_some_and(|since| now.saturating_sub(since) >= PATIENCE_MS) {
                let provider = self.agentic_state.fleet.chat(id).map_or(ProviderKind::Local, |chat| chat.provider);
                let free = self.agentic_state.waits.looked.map_or(0, |(_, free)| free);
                self.agentic_never_begins(id, format!(
                    "The computer had too little free memory for this agent. It takes about {} and {} have to stay free, but only {} are free. Close something and try again.",
                    gigabytes(needs(provider)), gigabytes(STAYS_FREE), gigabytes(free),
                ));
                continue;
            }
            self.agentic_state.waits.line.push(waiting);
        }
        !self.agentic_state.waits.line.is_empty()
    }

    /// Whether memory becomes free by itself, because an agent is at work or has a program that isn't needed. Such a program is
    /// ended. Its agent can still be written to, which starts it again.
    fn agentic_somebody_gives_back(&mut self) -> bool {
        let now = self.now_ms();
        let state = &mut self.agentic_state;
        // The memory of the one before has to be free and seen first, which may be enough.
        if state.waits.made_room_ms.is_some_and(|at| now.saturating_sub(at) < LOOKS_MS * 2) {
            return true;
        }
        let is_agent = |id: &u64| state.fleet.chat(*id).is_some_and(Chat::is_helper);
        let rests = state.programs.iter_mut().filter(|(id, _)| !state.turns.contains_key(id) && is_agent(id));
        let longest = rests.map(|(id, program)| (program.rests_for(), *id)).max();
        if let Some((_, id)) = longest {
            self.agentic_state.waits.made_room_ms = Some(now);
            self.agentic_end_program(id);
            return true;
        }
        let families = self.agentic_state.fleet.families();
        self.agentic_state.turns.keys().filter_map(|id| families.whole(*id)).any(|whole| whole.chat.is_helper() && !rows::waits_for(&whole))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_has_just_begun_counts_as_if_it_had_its_memory() {
        let mut waits = Waits { free: Some(4096 * MB), ..Waits::default() };
        assert_eq!(waits.free(5_000), 2048 * MB);
        waits.began.push((5_000, 700 * MB));
        assert_eq!(waits.free(5_500), 1348 * MB);
        // It is looked again only after a while, and by then the program has what it needs.
        waits.free = Some(3000 * MB);
        assert_eq!(waits.free(5_900), 1348 * MB);
        assert_eq!(waits.free(6_100), 252 * MB);
        assert_eq!(waits.free(15_000), 952 * MB);
        waits.free = Some(1000 * MB);
        assert_eq!(waits.free(16_100), 0);
    }

    #[test]
    fn the_computer_says_how_much_is_free() {
        let free = Waits::default().look();
        assert!(free > 64 * MB, "{free}");
    }
}
