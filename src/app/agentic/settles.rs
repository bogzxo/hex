//! What a turn has changed: noted while it runs, worked out on a thread when it is over, and taken back.

use std::collections::BTreeSet;
use std::sync::mpsc::{TryRecvError, channel};
use std::time::Instant;

use super::*;
use crate::agentic::undo::{Before, Held, Open, Reading, read_held};
use crate::app::HexApp;
use crate::app::agent_tools::what_changed;

/// So often a running turn is kept at most, in case Hex ends in the middle of it.
const KEEP_MS: u64 = 3_000;
/// And so often also when nothing was heard of it, because a command may still be at work.
const KEEP_ANYWAY_MS: u64 = 15_000;
/// The largest text that a change in the list shows.
const MOST_SHOWN: usize = 64 * 1024;
/// So long Hex waits at its end for what turns have changed.
const TO_SETTLE: Duration = Duration::from_secs(20);

/// What a turn has changed, once a thread has worked it out.
pub(super) struct Settled {
    number: u32,
    kept: std::io::Result<()>,
    stored: Vec<Stored>,
}

/// How far a running turn is kept.
#[derive(Default)]
pub(super) struct Keeping {
    works: Option<Receiver<Duration>>,
    /// Something was heard of the turn since.
    pub(super) has_news: bool,
    last_ms: u64,
    next_ms: u64,
}

impl HexApp {
    /// Follows a turn of `chat` from now on. The program may hear of it once the project has been read, which this gives.
    pub(super) fn agentic_follow_turn(&mut self, chat: u64, folder: &Path, asked: &str) -> Reading {
        let mut journal = ActiveTurn::begin(folder, asked);
        let before = journal.before.clone();
        let now = clock_ms();
        let honest = &mut self.agentic_state.honest;
        // The one before may not be kept yet.
        let last = honest.numbers.entry(chat).or_default();
        *last = undo_store().map_or(1, |store| store.next(chat)).max(*last + 1);
        journal.number = *last;
        honest.keeping.insert(chat, Keeping { last_ms: now, next_ms: now + KEEP_MS, ..Keeping::default() });
        honest.journals.insert(chat, journal);
        before
    }

    /// A file has this text now, from the person or from a tool. Each running turn hears of it, and knows its own. `None` when
    /// the file is gone.
    pub(in crate::app) fn agentic_file_saved(&mut self, path: &Path, text: Option<&str>) {
        let journals = &mut self.agentic_state.honest.journals;
        if journals.is_empty() {
            return;
        }
        let held = text.map_or_else(|| read_held(path).ok().flatten(), |text| Some(Held::from(text)));
        journals.values_mut().for_each(|journal| journal.saved_by_others(path, held.clone()));
    }

    /// What Hex has of the files that a turn has changed and that are open.
    fn agentic_open_files(&self, journal: &ActiveTurn) -> HashMap<String, Open> {
        let open = journal.paths().filter_map(|path| {
            let tab = self.editor.index_of_path(path).and_then(|at| self.editor.tab(at)).filter(|tab| !tab.is_diff());
            let in_scene = self.engine_unsaved_text(path);
            // While an editor shows a tab, its text is there and not in the tab.
            let unsaved = in_scene.or_else(|| self.documents_read_text(tab.filter(|tab| tab.is_dirty())?.id(), |document| document.text()));
            let open = Open { saved: tab.map(|tab| tab.saved_text().to_owned()), unsaved };
            Some((ActiveTurn::key_of(path), open))
        });
        open.collect()
    }

    /// Once a frame while agents work: keeps what they have changed so far.
    pub(super) fn agentic_keep_turns(&mut self) {
        let now = clock_ms();
        let Some(store) = undo_store().filter(|_| !self.agentic_state.honest.journals.is_empty()) else { return };
        let mut due = Vec::new();
        for id in self.agentic_state.honest.journals.keys() {
            let Some(keeping) = self.agentic_state.honest.keeping.get_mut(id) else { continue };
            if let Some(works) = &keeping.works {
                let took = match works.try_recv() {
                    Ok(took) => took,
                    Err(TryRecvError::Empty) => continue,
                    Err(TryRecvError::Disconnected) => Duration::ZERO,
                };
                keeping.works = None;
                // A project that takes long to look at is looked at less often.
                keeping.next_ms = now + KEEP_MS.max(u64::try_from(took.as_millis()).unwrap_or(u64::MAX).saturating_mul(20));
            }
            if now >= keeping.next_ms && (keeping.has_news || now >= keeping.last_ms + KEEP_ANYWAY_MS) {
                due.push(*id);
            }
        }
        for id in due {
            let Some(journal) = self.agentic_state.honest.journals.get(&id).cloned() else { continue };
            let open = self.agentic_open_files(&journal);
            let (send, works) = channel();
            let store = store.clone();
            let _ = std::thread::Builder::new().name("agent-keep".to_owned()).spawn(move || {
                let began = Instant::now();
                let _ = store.keep(id, journal.number, journal.label(), &journal.settle(&open));
                let _ = send.send(began.elapsed());
            });
            if let Some(keeping) = self.agentic_state.honest.keeping.get_mut(&id) {
                (keeping.works, keeping.has_news, keeping.last_ms) = (Some(works), false, now);
            }
        }
    }

    /// The agent is done. What it has changed is worked out on a thread, and the rest waits for that.
    pub(super) fn agentic_turn_finished(&mut self, id: u64) {
        let honest = &mut self.agentic_state.honest;
        let keeping = honest.keeping.remove(&id).and_then(|keeping| keeping.works);
        let Some((mut journal, store)) = honest.journals.remove(&id).zip(undo_store()) else {
            self.agentic_turn_settled(id);
            return;
        };
        // What the others say they have changed isn't of this chat.
        let own: BTreeSet<String> = journal.paths().map(ActiveTurn::key_of).collect();
        for path in honest.journals.values().flat_map(ActiveTurn::paths).filter(|path| !own.contains(&ActiveTurn::key_of(path))) {
            journal.saved_by_others(path, read_held(path).ok().flatten());
        }
        let open = self.agentic_open_files(&journal);
        let wake = self.tools.debug.waker();
        let (send, settled) = channel();
        let _ = std::thread::Builder::new().name("agent-settle".to_owned()).spawn(move || {
            if let Some(keeping) = keeping {
                let _ = keeping.recv();
            }
            let stored = journal.settle(&open);
            let kept = store.keep(id, journal.number, journal.label(), &stored);
            // Hex may be gone by then.
            let _ = send.send(Settled { number: journal.number, kept, stored });
            if let Some(wake) = wake {
                wake();
            }
        });
        self.agentic_state.honest.settling.insert(id, settled);
    }

    /// Once a frame: the turns whose changes are known now.
    pub(super) fn agentic_poll_settled(&mut self) {
        let ready = self.agentic_state.honest.settling.iter().filter_map(|(id, settled)| match settled.try_recv() {
            Ok(settled) => Some((*id, Some(settled))),
            Err(TryRecvError::Disconnected) => Some((*id, None)),
            Err(TryRecvError::Empty) => None,
        });
        let ready: Vec<_> = ready.collect();
        for (id, settled) in ready {
            self.agentic_state.honest.settling.remove(&id);
            self.agentic_state.honest.shown_turns = None;
            if self.agentic_state.fleet.chat(id).is_none() {
                if let Some(store) = undo_store() {
                    store.forget(id);
                }
                continue;
            }
            if let Some(Settled { number, kept, stored }) = settled {
                if let Err(error) = kept {
                    self.set_status(format!("This turn can't be undone from here, it wasn't kept: {error}"), true);
                }
                for it in stored.iter().filter(|it| !it.unsaved) {
                    for other in self.agentic_state.honest.journals.values_mut() {
                        other.saved_by_others(&it.path, it.after.clone());
                    }
                }
                self.agentic_list_changes(id, number, &stored);
            }
            self.agentic_state.dirty = true;
            self.agentic_turn_settled(id);
            self.agentic_save_chats();
        }
    }

    /// Whether Hex still looks at what the last turn of this chat has changed.
    pub(super) fn agentic_is_settling(&self, id: u64) -> bool {
        self.agentic_state.honest.settling.contains_key(&id)
    }

    /// Puts into the list of a chat what its program didn't say, or only half: what its commands changed, and what a file was.
    fn agentic_list_changes(&mut self, id: u64, turn: u32, stored: &[Stored]) {
        let root = self.primary_root();
        let shown: Vec<String> = stored.iter().map(|it| self.agent_tools_shown(&it.path)).collect();
        let Some(chat) = self.agentic_state.fleet.chat_mut(id) else { return };
        for (it, shown) in stored.iter().zip(shown) {
            let key = ActiveTurn::key_of(&it.path);
            let mut is_listed = false;
            let mut fills = None;
            chat.changes.retain_mut(|change| {
                if change.turn.is_some() || ActiveTurn::key_of(&agent_path(root.as_deref(), &change.path)) != key {
                    return true;
                }
                // A program calls a text that it writes as a whole new, also where there was one.
                let was_there = matches!(it.before, Before::Held(_)) && it.after.is_some();
                if change.old.is_empty() && (change.new.is_empty() || was_there) {
                    fills.get_or_insert_with(|| change.path.clone());
                    return false;
                }
                change.turn = Some(turn);
                is_listed = true;
                true
            });
            if is_listed {
                continue;
            }
            let text = |held: Option<&Held>| held.and_then(Held::text).unwrap_or_default().to_owned();
            let before = match &it.before {
                Before::Held(held) => text(Some(held)),
                _ => String::new(),
            };
            let after = text(it.after.as_ref());
            let tool = match (&it.before, &it.after) {
                (_, None) => "Delete",
                (Before::Absent, _) => "Write",
                _ => "Edit",
            };
            let (old, new) = if tool == "Edit" { what_changed(&before, &after) } else { (before, after) };
            let [old, new] = [old, new].map(|text| if text.len() > MOST_SHOWN { String::new() } else { text });
            let path = fills.unwrap_or(shown);
            chat.changes.push(FileChange { path, tool: tool.to_owned(), old, new, line: None, turn: Some(turn) });
        }
    }

    /// Takes back what the turns have changed in this file that are in the list. `None` when they aren't all kept, and an error
    /// when something was changed since.
    pub(super) fn agentic_reject_by_turns(&mut self, id: u64, path: &str) -> Option<Result<(), String>> {
        let chat = self.agentic_state.fleet.chat(id)?;
        let turns = chat.changes.iter().filter(|change| change.path == path).map(|change| change.turn).collect::<Option<BTreeSet<u32>>>()?;
        let store = undo_store()?;
        let key = ActiveTurn::key_of(&self.agentic_file_path(path));
        let mut steps = Vec::new();
        // The last one first, as each stands on the one before it.
        for turn in turns.into_iter().rev() {
            let at = store.summaries(id).into_iter().find(|it| it.number == turn)?.files.into_iter().find(|file| ActiveTurn::key_of(&file.path) == key)?.at;
            steps.push((turn, at, store.load(id, turn, at)?));
        }
        let stored: Vec<&Stored> = steps.iter().map(|(_, _, stored)| stored).collect();
        let done = self.agentic_plan_undo(0, &stored, None).and_then(|planned| self.agentic_apply_undo(&planned));
        if done.is_ok() {
            steps.iter().for_each(|(turn, at, _)| store.taken_back(id, *turn, vec![(*at, None)]));
            self.agentic_state.honest.shown_turns = None;
        }
        Some(done)
    }

    /// Waits for an undo that the disk still writes.
    pub(super) fn agentic_end_undo(&mut self) {
        if let Some(undoing) = &self.agentic_state.honest.undoing {
            let ready = undoing.written.recv().unwrap_or_default();
            self.agentic_finish_undo(ready);
        }
    }

    /// At the end of Hex: what the turns have changed that still run, and what threads still work out.
    pub(super) fn agentic_settle_all(&mut self, mut ends: HashMap<u64, Box<dyn FnOnce() + Send>>) {
        // Somebody who takes a turn back and closes Hex wants both.
        self.agentic_end_undo();
        let store = undo_store();
        let journals: Vec<(u64, ActiveTurn)> = self.agentic_state.honest.journals.drain().collect();
        for (id, journal) in journals {
            let open = self.agentic_open_files(&journal);
            let (end, store) = (ends.remove(&id), store.clone());
            self.farewell.run("hex-close-agent", move || {
                // Nothing is changed any more once the program is gone.
                if let Some(end) = end {
                    end();
                }
                if let Some(store) = store {
                    let _ = store.keep(id, journal.number, journal.label(), &journal.settle(&open));
                }
            });
        }
        for (_, end) in ends {
            self.farewell.run("hex-close-agent", end);
        }
        for (_, settled) in self.agentic_state.honest.settling.drain() {
            self.farewell.run("hex-close-turn", move || drop(settled.recv_timeout(TO_SETTLE)));
        }
    }
}
