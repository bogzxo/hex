//! A game of the person that stopped, and the agent that repairs it.
//!
//! Hex asks first, on a card. The person can say that it is always done in this project, and then it begins by itself, but only
//! in a trusted folder, not while another chat works, and not while somebody looks for a mistake with breakpoints.
//!
//! What an agent says of its repair isn't enough. The same inputs are played once more, and a new test counts only if it fails
//! without the repair. After three tries that don't hold, or when it takes too much, it is over. What was changed until then
//! stands among the changes of the chat, and "Reject All" takes it back.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError};

use horizon_agent::Cancel;

use super::*;
use crate::app::HexApp;
use crate::app::agent_tools::repair::{Read, Texts, Tried};
use crate::trust_record::{Kind, Record};

/// The commands of the card, which also stand in the list of all commands.
pub(super) const REPAIR: &str = "agentic.repair";
pub(super) const ALWAYS: &str = "agentic.repair_always";
const NOT_NOW: &str = "agentic.repair_not_now";
/// Shows the chat that repairs, or that has repaired.
const SHOW: &str = "agentic.repair_show";

const MOST_TRIES: u32 = 3;
/// What it may take for one crash. What the program reads again from its maker's cache isn't in it.
const MOST_TOKENS: u64 = 150_000;

pub(super) const BY_ITSELF: Kind = Kind {
    word: "repaired_by_agents",
    about: "// The projects in which an agent repairs a game that stopped, without asking first.\n",
};

/// How a game stopped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::app) struct Stopped {
    pub(in crate::app) root: PathBuf,
    /// Why, in one line.
    pub(in crate::app) why: String,
    /// Which of the games it was that Hex has started.
    pub(in crate::app) run: u64,
}

enum Step {
    /// The person hasn't answered this card yet.
    Asks(String),
    /// Another chat works and may change the same files.
    Waits,
    /// Hex reads the crash for the first message.
    Reads(Receiver<Result<Read, String>>),
    Works,
    /// Hex plays the same inputs.
    Tries(Receiver<Tried>),
}

struct Repair {
    stopped: Stopped,
    step: Step,
    chat: Option<u64>,
    /// The files of the game before anything was repaired.
    before: Texts,
    tries: u32,
    /// How many changes the chat had made when the same inputs were last played, and whether the game went on.
    played: Option<(usize, bool)>,
    cancel: Cancel,
}

impl Drop for Repair {
    fn drop(&mut self) {
        self.cancel.stop();
    }
}

#[derive(Default)]
pub(super) struct Repairs {
    now: Option<Repair>,
    /// The last game that stopped, for the command.
    last: Option<Stopped>,
    /// The fault in the debugger that was seen already.
    trap: Option<(u64, String)>,
    /// Where the person said no, which holds until Hex is closed.
    refused: HashSet<PathBuf>,
    pub(super) by_itself: Option<Record>,
    /// The chat of the last repair.
    shown: Option<u64>,
}

impl Repairs {
    /// The projects that are repaired without a question. They lie in Hex's own folder, where no project can add itself.
    pub(super) fn by_itself(&mut self) -> &mut Record {
        permits::kept(BY_ITSELF, &mut self.by_itself)
    }

    fn is_by_itself(&mut self, root: &Path) -> bool {
        self.by_itself().sum_of(&key(root)).is_some()
    }
}

fn key(root: &Path) -> String {
    root.to_string_lossy().into_owned()
}

/// `tick 5: Gate.on tick faulted at scripts/Gate.hor:7: It is empty` in the words that a person needs.
pub(in crate::app) fn in_short(fault: &str) -> String {
    let fault = fault.trim();
    if let Some((_, rest)) = fault.split_once(" faulted at ")
        && let Some((place, why)) = rest.split_once(": ")
    {
        return format!("{} ({place})", why.trim_end_matches('.'));
    }
    fault.split_once(" faulted: ").map_or(fault, |(_, why)| why).trim_end_matches('.').to_owned()
}

/// What the agent is asked first.
fn first_message(told: &str, by_script: bool) -> String {
    let test = if by_script {
        " When it says PASSED, call crash with make_test and run that test. It has to fail without your repair."
    } else {
        ""
    };
    format!(
        "The game of this project has stopped. This is what the crash tool of Hex says about it:\n\n{told}\n\nFind the reason and repair it, with as small a change as the reason needs. If the values above don't explain it, time_travel shows how they came about. Repair the reason, and don't just skip the line that failed. Then call crash with try_again, which plays the same inputs with your repair.{test} At the end say in two or three sentences what was wrong and what you have changed."
    )
}

fn next_message(told: &str) -> String {
    format!("Hex has played the same inputs once more with what you have changed:\n\n{told}\n\nFind out why, and go on.")
}

/// Whether two chats have changed the same file.
fn share_a_file(one: &ActiveTurn, other: &ActiveTurn) -> Option<PathBuf> {
    one.paths().find(|path| other.paths().any(|there| same_debug_source(path, there))).map(Path::to_path_buf)
}

impl HexApp {
    /// Once a frame.
    pub(super) fn agentic_look_after_repair(&mut self) {
        if let Some(stopped) = self.engine_take_stopped().or_else(|| self.agentic_new_trap()) {
            self.agentic_game_stopped(stopped);
        }
        let run = self.engine_run_number();
        let Some(repair) = &mut self.agentic_state.repairs.now else { return };
        let is_past = repair.stopped.run != run;
        // With a change that isn't enough yet the game fails again, and the debugger holds the tick. Scripts that are saved then
        // wait for its end, and whoever said yes to the repair doesn't have to press Continue for each of them.
        let holds = matches!(repair.step, Step::Works | Step::Tries(_)) && !is_past && self.tools.debug.is_game() && self.tools.debug.is_trapped();
        if holds {
            self.tools.debug.continue_execution();
        }
        match &mut repair.step {
            Step::Asks(card) if is_past => {
                let card = std::mem::take(card);
                self.agentic_state.repairs.now = None;
                self.shell_take_back(&[card]);
            }
            Step::Waits | Step::Reads(_) if is_past => self.agentic_state.repairs.now = None,
            Step::Asks(_) => {}
            Step::Waits => {
                if !self.agentic_others_work(None) {
                    self.agentic_read_the_crash();
                }
            }
            Step::Reads(read) => match read.try_recv() {
                Ok(Ok(read)) => self.agentic_begin_repair(read),
                Ok(Err(why)) => self.agentic_end_repair(&why, false),
                Err(TryRecvError::Disconnected) => self.agentic_end_repair("The crash couldn't be read.", true),
                Err(TryRecvError::Empty) => {}
            },
            Step::Works => self.agentic_watch_repair(),
            Step::Tries(tried) => match tried.try_recv() {
                Ok(tried) => self.agentic_repair_tried(tried),
                Err(TryRecvError::Disconnected) => self.agentic_end_repair("Nobody could look whether the repair holds. Play the game.", true),
                Err(TryRecvError::Empty) => {}
            },
        }
    }

    /// A script that failed while the debugger looks into the game. The tick stands still there.
    fn agentic_new_trap(&mut self) -> Option<Stopped> {
        let debug = &self.tools.debug;
        if !(debug.is_game() && debug.is_trapped()) {
            return None;
        }
        let place = debug.frames().first().and_then(|frame| Some(format!("{}:{}", Path::new(frame.file.as_ref()?).file_name()?.to_string_lossy(), frame.line + 1)));
        let why = debug.trap_text()?;
        let why = why.trim_end_matches('.');
        let why = place.map_or_else(|| why.to_owned(), |place| format!("{why} ({place})"));
        let seen = Some((self.engine_run_number(), why.clone()));
        if self.agentic_state.repairs.trap == seen {
            return None;
        }
        let run = self.engine_run_number();
        self.agentic_state.repairs.trap = seen;
        Some(Stopped { root: self.engine_root()?, why, run })
    }

    /// The agent that would repair it: the one for new chats, or the first that is there. The model on this computer has no tools.
    fn agentic_repairer(&mut self) -> Option<ProviderKind> {
        self.agentic_know_providers();
        let state = &self.agentic_state;
        let is_there = |kind: &ProviderKind| state.providers.iter().any(|info| info.kind == *kind && info.status.is_ready());
        // The model on this computer repairs only for whoever chose it. Most are too small for that.
        let others = || state.providers.iter().map(|info| info.kind).filter(|kind| *kind != ProviderKind::Local).find(is_there);
        state.default_provider.filter(is_there).or_else(others)
    }

    fn agentic_game_stopped(&mut self, stopped: Stopped) {
        self.agentic_state.repairs.last = Some(stopped.clone());
        let is_busy = self.agentic_state.repairs.now.is_some();
        if is_busy || self.agentic_state.repairs.refused.contains(&stopped.root) || !self.tools.is_workspace_trusted() {
            return;
        }
        let Some(agent) = self.agentic_repairer() else { return };
        // Whoever has breakpoints is looking for something, and an agent would take the game from them.
        if self.tools.debug.script_breakpoints() == 0 && self.agentic_state.repairs.is_by_itself(&stopped.root) {
            self.agentic_repair(stopped);
            return;
        }
        let card = format!("The game stopped: {}. {} can look for the reason and repair it. For that it changes files, plays the game and runs its tests.", stopped.why, agent.title());
        let command = |command: &str| AppAction::RunCommand(command.to_owned());
        let buttons = vec![
            NoticeAction::new("Repair It", command(REPAIR)),
            NoticeAction::new("Always in This Project", command(ALWAYS)),
            NoticeAction::new("Not Now", command(NOT_NOW)),
        ];
        self.agentic_new_repair(stopped, Step::Asks(card.clone()));
        self.shell_ask(NoticeSeverity::Warning, card, buttons, Some(command(NOT_NOW)));
    }

    fn agentic_new_repair(&mut self, stopped: Stopped, step: Step) {
        self.agentic_state.repairs.now = Some(Repair { stopped, step, chat: None, before: Texts::new(), tries: 0, played: None, cancel: Cancel::default() });
    }

    /// The commands of the card. Gives `false` for others.
    pub(super) fn agentic_repair_command(&mut self, command: &str) -> bool {
        match command {
            REPAIR => self.agentic_repair_now(),
            ALWAYS => self.agentic_repair_always(),
            NOT_NOW => {
                if let Some(repair) = self.agentic_state.repairs.now.take_if(|repair| matches!(repair.step, Step::Asks(_))) {
                    self.agentic_state.repairs.refused.insert(repair.stopped.root.clone());
                }
            }
            SHOW => {
                if let Some(chat) = self.agentic_state.repairs.shown {
                    self.agentic_set_active(true);
                    self.agentic_select(chat);
                }
            }
            _ => return false,
        }
        true
    }

    fn agentic_repair_now(&mut self) {
        let asked = self.agentic_state.repairs.now.take_if(|repair| matches!(repair.step, Step::Asks(_)));
        if let Some(asked) = &asked
            && let Step::Asks(card) = &asked.step
        {
            self.shell_take_back(std::slice::from_ref(card));
        }
        if self.agentic_state.repairs.now.is_some() {
            self.set_status("An agent repairs the game already.", false);
            return;
        }
        let run = self.engine_run_number();
        let stopped = asked.map(|asked| asked.stopped.clone()).or_else(|| self.agentic_state.repairs.last.clone()).filter(|stopped| stopped.run == run);
        let Some(stopped) = stopped else {
            self.set_status("The game hasn't stopped by a fault, so there is nothing to repair.", false);
            return;
        };
        if self.agentic_repairer().is_none() {
            self.set_status("No agent is there that could repair it. Agents, New Chat says which there are.", true);
            return;
        }
        let root = stopped.root.clone();
        if self.tools_may_run("The agent", &root, Self::agentic_repair_now) {
            self.agentic_state.repairs.refused.remove(&stopped.root);
            self.agentic_repair(stopped);
        }
    }

    /// Switches it on or off for the project that is open. Where a game waits for it, the repair begins.
    fn agentic_repair_always(&mut self) {
        let waits = self.agentic_state.repairs.now.as_ref().filter(|repair| matches!(repair.step, Step::Asks(_))).map(|repair| repair.stopped.root.clone());
        let is_asked = waits.is_some();
        let Some(root) = waits.or_else(|| self.engine_root()) else {
            self.set_status("Open the folder of a game first.", true);
            return;
        };
        let was = !is_asked && self.agentic_state.repairs.is_by_itself(&root);
        let record = self.agentic_state.repairs.by_itself();
        let kept = if was { record.take_back(&key(&root)) } else { permits::give(record, key(&root)) };
        if let Err(why) = kept {
            self.set_status(format!("This can't be kept: {why}"), true);
        } else if was {
            self.set_status("When the game of this project stops, Hex asks first again.", false);
        } else {
            self.agentic_state.repairs.refused.remove(&root);
            self.set_status("When the game of this project stops, an agent repairs it by itself.", false);
        }
        if is_asked {
            self.agentic_repair_now();
        }
    }

    /// Whether an agent repairs a game of the open project without asking first. `None` where no game is open.
    pub(super) fn agentic_repairs_by_itself(&mut self) -> Option<bool> {
        let root = self.engine_root()?;
        Some(self.agentic_state.repairs.is_by_itself(&root))
    }

    /// Whether another chat than `but` is at work and not only makes a plan.
    fn agentic_others_work(&self, but: Option<u64>) -> bool {
        let state = &self.agentic_state;
        state.turns.keys().any(|id| Some(*id) != but && state.fleet.chat(*id).is_some_and(|chat| chat.mode != PermissionMode::Plan))
    }

    fn agentic_repair(&mut self, stopped: Stopped) {
        self.agentic_new_repair(stopped, Step::Waits);
        if self.agentic_others_work(None) {
            self.set_status("The game stopped. It is repaired as soon as the other chats are done.", false);
        } else {
            self.agentic_read_the_crash();
        }
    }

    fn agentic_read_the_crash(&mut self) {
        // The fault ends the tick only when the debugger lets it go.
        if self.tools.debug.is_game() && self.tools.debug.is_trapped() {
            self.tools.debug.continue_or_pause();
        }
        let Some((root, cancel)) = self.agentic_state.repairs.now.as_ref().map(|repair| (repair.stopped.root.clone(), repair.cancel.clone())) else { return };
        let read = self.agent_tools_read_crash(root, cancel);
        match (read, &mut self.agentic_state.repairs.now) {
            (Some(read), Some(repair)) => repair.step = Step::Reads(read),
            _ => self.agentic_end_repair("The agents have no tools of Hex in this run, so the game can't be repaired by one.", true),
        }
    }

    fn agentic_begin_repair(&mut self, read: Read) {
        let Some(kind) = self.agentic_repairer() else {
            self.agentic_end_repair("No agent is there that could repair the game.", true);
            return;
        };
        let was = self.agentic_state.fleet.selected;
        let chat = self.agentic_state.fleet.new_chat(kind, clock_ms());
        let Some(repair) = &mut self.agentic_state.repairs.now else { return };
        (repair.step, repair.chat, repair.before) = (Step::Works, Some(chat), read.before);
        let title = title_from(&repair.stopped.why);
        let by_script = !read.told.contains("The program of");
        self.agentic_state.repairs.shown = Some(chat);
        if let Some(chat) = self.agentic_state.fleet.chat_mut(chat) {
            chat.title = title;
            // Whoever said yes to the repair said yes to changes of files. The rest is asked as in every chat.
            chat.mode = PermissionMode::AcceptEdits;
        }
        self.agentic_send(first_message(&read.told, by_script));
        // Who is writing to another chat stays there.
        if self.agentic_state.active && was.is_some() {
            self.agentic_state.fleet.selected = was;
        }
        if self.agentic_state.turns.contains_key(&chat) {
            self.set_status(format!("The game stopped, and {} repairs it.", kind.title()), false);
        } else {
            self.agentic_end_repair("The agent couldn't begin.", true);
        }
    }

    /// Whether a chat repairs a game, and so may play it and run its tests without asking once more.
    pub(in crate::app) fn agentic_repairs(&self, chat: u64) -> bool {
        self.agentic_state.repairs.now.as_ref().is_some_and(|repair| repair.chat == Some(chat))
    }

    fn agentic_repair_of(&mut self, chat: u64) -> Option<&mut Repair> {
        self.agentic_state.repairs.now.as_mut().filter(|repair| repair.chat == Some(chat))
    }

    fn agentic_changes_of(&self, chat: u64) -> usize {
        self.agentic_state.fleet.families().changes(chat).len()
    }

    /// How often this chat may still play the same inputs. `None` for one that repairs nothing.
    pub(in crate::app) fn agentic_tries_left(&mut self, chat: u64) -> Option<u32> {
        self.agentic_repair_of(chat).map(|repair| MOST_TRIES.saturating_sub(repair.tries))
    }

    /// The same inputs were played with what the chat has changed. One that changed nothing since the last time hasn't tried anything.
    pub(in crate::app) fn agentic_tried(&mut self, chat: u64, holds: bool) -> Option<u32> {
        let changes = self.agentic_changes_of(chat);
        let repair = self.agentic_repair_of(chat)?;
        let is_new = repair.played.map_or(changes > 0, |(before, _)| changes > before);
        repair.tries += u32::from(is_new && !holds);
        repair.played = Some((changes, holds));
        self.agentic_tries_left(chat)
    }

    /// Looks at the agent while it works.
    fn agentic_watch_repair(&mut self) {
        let Some(id) = self.agentic_state.repairs.now.as_ref().and_then(|repair| repair.chat) else { return };
        let state = &self.agentic_state;
        let Some(chat) = state.fleet.chat(id) else {
            self.agentic_state.repairs.now = None;
            return;
        };
        let journals = &state.honest.journals;
        let shared = journals.get(&id).and_then(|own| journals.iter().filter(|(other, _)| **other != id).find_map(|(_, other)| share_a_file(own, other)));
        let why = if chat.tokens > MOST_TOKENS {
            format!("The repair has taken more than {MOST_TOKENS} tokens, so Hex has stopped it.")
        } else if let Some(file) = shared {
            let name = file.file_name().unwrap_or_default().to_string_lossy().into_owned();
            format!("Another chat changes {name} too, so Hex has stopped the repair.")
        } else {
            return;
        };
        if let Some(turn) = self.agentic_state.turns.get(&id) {
            turn.stop();
        }
        if let Some(chat) = self.agentic_state.fleet.chat_mut(id) {
            chat.state = ChatState::Stopped;
        }
        self.agentic_end_repair(&why, true);
    }

    /// The agent is done, or says so.
    pub(super) fn agentic_repair_turn_ended(&mut self, id: u64) {
        let (changes, state) = (self.agentic_changes_of(id), self.agentic_state.fleet.chat(id).map(|chat| chat.state));
        let run = self.engine_run_number();
        let Some(repair) = self.agentic_repair_of(id) else { return };
        let (root, before, cancel) = (repair.stopped.root.clone(), repair.before.clone(), repair.cancel.clone());
        let is_past = repair.stopped.run != run;
        let (played, tries) = (repair.played, repair.tries);
        if state != Some(ChatState::Done) {
            // It was stopped or it failed, and the chat says so.
            self.agentic_state.repairs.now = None;
            return;
        }
        let tried = match played {
            Some((at, true)) if at == changes => self.agent_tools_prove_tests(root, before, cancel),
            _ if changes == 0 => {
                self.agentic_end_repair("The agent has changed nothing, so the game would stop again.", true);
                return;
            }
            Some((at, false)) if at == changes => {
                let why = if tries >= MOST_TRIES { "Three tries didn't repair the game." } else { "The agent found no repair that holds." };
                self.agentic_end_repair(&format!("{why} What it has changed is still there, Reject All takes it back."), true);
                return;
            }
            _ if is_past => {
                self.agentic_end_repair("The game was started anew meanwhile, so the same inputs couldn't be played again. Play it to see whether the repair holds.", true);
                return;
            }
            _ => self.agent_tools_try_repair(root, before, cancel),
        };
        match (tried, self.agentic_repair_of(id)) {
            (Some(tried), Some(repair)) => repair.step = Step::Tries(tried),
            _ => self.agentic_state.repairs.now = None,
        }
    }

    /// Hex has played the same inputs.
    fn agentic_repair_tried(&mut self, tried: Tried) {
        let Some(id) = self.agentic_state.repairs.now.as_ref().and_then(|repair| repair.chat) else { return };
        match tried {
            Tried::Holds(tests) => {
                for test in tests {
                    self.agentic_stamp(id, test);
                }
                self.agentic_end_repair("The same inputs don't stop the game any more.", false);
            }
            Tried::Unknown(why) => self.agentic_end_repair(&format!("Hex couldn't see whether the repair holds. {why}"), true),
            Tried::Fails(told) => {
                let left = self.agentic_tried(id, false).unwrap_or(0);
                let tokens = self.agentic_state.fleet.chat(id).map_or(0, |chat| chat.tokens);
                if left == 0 || tokens > MOST_TOKENS {
                    self.agentic_end_repair("Three tries didn't repair the game. What was changed is still there, Reject All takes it back.", true);
                    return;
                }
                if let Some(repair) = self.agentic_repair_of(id) {
                    repair.step = Step::Works;
                }
                self.agentic_send_to(id, next_message(&told));
                if !self.agentic_state.turns.contains_key(&id) {
                    self.agentic_end_repair("The agent couldn't go on.", true);
                }
            }
        }
    }

    /// It is over. The chat says how it went, and so does a card for whoever is somewhere else.
    /// Agents were switched off: nobody repairs the game that stopped, and nobody is asked about it.
    pub(super) fn agentic_drop_repair(&mut self) {
        if let Some(repair) = self.agentic_state.repairs.now.take()
            && let Step::Asks(card) = &repair.step
        {
            self.shell_take_back(std::slice::from_ref(card));
        }
    }

    fn agentic_end_repair(&mut self, how: &str, is_bad: bool) {
        let Some(repair) = self.agentic_state.repairs.now.take() else { return };
        let Some(chat) = repair.chat else {
            self.set_status(how.to_owned(), is_bad);
            return;
        };
        self.agentic_stamp(chat, how.to_owned());
        self.agentic_save_chats();
        if !self.agentic_state.active {
            let severity = if is_bad { NoticeSeverity::Warning } else { NoticeSeverity::Info };
            let show = NoticeAction::new("Show the Chat", AppAction::RunCommand(SHOW.to_owned()));
            self.shell_ask(severity, format!("{}: {how}", repair.stopped.why), vec![show], None);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::shortcut_tests::with_a_file;

    #[test]
    fn a_fault_is_told_with_its_reason_first() {
        assert_eq!(in_short("tick 1846: Compass.on tick faulted at scripts/Compass.hor:7: There is nothing at 0, it is empty."), "There is nothing at 0, it is empty (scripts/Compass.hor:7)");
        assert_eq!(in_short("tick 3: Gate.on ready faulted: the engine refuses it"), "the engine refuses it");
        assert_eq!(in_short("out of memory"), "out of memory");
    }

    #[test]
    fn only_a_script_that_failed_gets_a_test() {
        assert!(first_message("told", true).contains("make_test"));
        assert!(!first_message("told", false).contains("make_test"));
    }

    fn with_a_repair() -> (HexApp, u64) {
        let mut app = HexApp::new(crate::app::LaunchOptions::default());
        let chat = app.agentic_state.fleet.new_chat(ProviderKind::ClaudeCode, 0);
        app.agentic_new_repair(Stopped { root: PathBuf::from("/yard"), why: "it is empty".to_owned(), run: 0 }, Step::Works);
        app.agentic_state.repairs.now.as_mut().expect("a repair").chat = Some(chat);
        (app, chat)
    }

    fn change(app: &mut HexApp, chat: u64) {
        let chat = app.agentic_state.fleet.chat_mut(chat).expect("a chat");
        chat.changes.push(FileChange { path: "a.hor".to_owned(), tool: "Edit".to_owned(), old: "a".to_owned(), new: "b".to_owned(), ..FileChange::default() });
    }

    #[test]
    fn a_repair_has_three_tries_and_only_changes_count() {
        let (mut app, chat) = with_a_repair();
        assert_eq!(app.agentic_tries_left(chat), Some(3));
        assert_eq!(app.agentic_tried(chat, false), Some(3), "nothing was changed yet");
        for left in [2, 1, 0] {
            change(&mut app, chat);
            assert_eq!(app.agentic_tried(chat, false), Some(left));
            assert_eq!(app.agentic_tried(chat, false), Some(left), "the same once more");
        }
        assert_eq!(app.agentic_tries_left(chat + 1), None, "another chat repairs nothing");
        // Now the agent ends its turn, and it is over.
        app.agentic_state.fleet.chat_mut(chat).expect("a chat").state = ChatState::Done;
        app.agentic_repair_turn_ended(chat);
        assert!(!app.agentic_repairs(chat));
        let said = &app.agentic_state.fleet.chat(chat).expect("a chat").messages.last().expect("a line").text;
        assert!(said.starts_with("Three tries didn't repair the game."), "{said}");
    }

    #[test]
    fn a_repair_ends_when_it_takes_too_much_or_another_chat_changes_the_same_file() {
        let (mut app, chat) = with_a_repair();
        app.agentic_state.fleet.chat_mut(chat).expect("a chat").tokens = MOST_TOKENS;
        app.agentic_watch_repair();
        assert!(app.agentic_repairs(chat));
        app.agentic_state.fleet.chat_mut(chat).expect("a chat").tokens += 1;
        app.agentic_watch_repair();
        assert!(!app.agentic_repairs(chat));

        let (mut app, chat) = with_a_repair();
        let folder = std::env::temp_dir();
        for (id, file) in [(chat, "Gate.hor"), (chat + 1, "Door.hor")] {
            let mut turn = ActiveTurn::begin(&folder.join("nothing-here"), "");
            turn.touched(&folder.join(file), "Edit", "a", "b");
            app.agentic_state.honest.journals.insert(id, turn);
        }
        app.agentic_watch_repair();
        assert!(app.agentic_repairs(chat), "they change different files");
        app.agentic_state.honest.journals.get_mut(&(chat + 1)).expect("a turn").touched(&folder.join("Gate.hor"), "Edit", "a", "b");
        app.agentic_watch_repair();
        assert!(!app.agentic_repairs(chat));
        let said = &app.agentic_state.fleet.chat(chat).expect("a chat").messages.last().expect("a line").text;
        assert_eq!(said, "Another chat changes Gate.hor too, so Hex has stopped the repair.");
    }

    #[test]
    fn nothing_is_repaired_or_asked_in_a_folder_that_is_not_trusted() {
        let (mut window, folder) = with_a_file("repair-untrusted");
        let app = crate::app::shortcut_tests::app(&mut window);
        app.agentic_state.looked = true;
        app.agentic_state.providers = vec![ProviderInfo { status: ProviderStatus::Ready, ..ProviderInfo::checking(ProviderKind::ClaudeCode) }];
        app.agentic_state.repairs.by_itself = Some(Record::empty(BY_ITSELF));
        let root = folder.join("project");
        permits::give(app.agentic_state.repairs.by_itself(), key(&root)).expect("kept");
        assert!(!app.tools.is_workspace_trusted());
        // Other tests leave their chats in the same folder.
        let chats = app.agentic_state.fleet.chats.len();
        app.agentic_game_stopped(Stopped { root, why: "it is empty".to_owned(), run: 0 });
        assert!(app.agentic_state.repairs.now.is_none() && app.agentic_state.fleet.chats.len() == chats);
        drop(window);
        let _ = std::fs::remove_dir_all(folder);
    }
}
