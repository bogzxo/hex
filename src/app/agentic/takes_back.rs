//! Taking back what agents have changed: a file of the list, or a turn with all that its agents did, one file of it or one hunk.
//!
//! Nothing is written over what was changed later. And where a command has written a file while others were at work too, nobody
//! knows for certain whose it is. Then the person is asked first, with the whole path.

use std::collections::BTreeMap;

use super::*;
use crate::agentic::family::Whole;
use crate::app::HexApp;
use crate::editor::paths_equal;

/// The commands of the two answers.
pub(super) const TAKE_BACK: &str = "agentic.take_it_back";
pub(super) const LEAVE: &str = "agentic.leave_it";
/// The most paths that a question names.
const MOST_NAMED: usize = 8;

/// An agent with a program of its own.
struct Agent {
    id: u64,
    name: String,
    /// The chat whose program has started it, and in which turn.
    by: u64,
    turn: Option<u32>,
}

/// Which chat has started which agents with programs of their own. With this another thread can look through the kept turns.
pub(super) struct Started(Vec<Agent>);

impl Started {
    pub(super) fn of(fleet: &Fleet) -> Self {
        let agents = fleet.chats.iter().filter_map(|chat| {
            let helper = chat.helper.as_ref().filter(|helper| helper.inside.is_none())?;
            Some(Agent { id: chat.id, name: rows::named(chat).to_owned(), by: fleet.program_of(helper.of), turn: helper.turn })
        });
        Self(agents.collect())
    }

    /// The turns that are taken back with a turn of a chat: itself, and those of the agents that were started in it. The ones
    /// that ended last come first.
    fn turns_of(&self, store: &UndoStore, chat: u64, turn: u32) -> Vec<(u64, u32)> {
        let mut turns = vec![(chat, turn)];
        let mut at = 0;
        while let Some(&(chat, turn)) = turns.get(at) {
            for agent in self.0.iter().rev().filter(|agent| agent.by == chat && agent.turn == Some(turn)) {
                let of_it = store.numbers(agent.id).into_iter().rev().map(|turn| (agent.id, turn));
                let new: Vec<(u64, u32)> = of_it.filter(|turn| !turns.contains(turn)).collect();
                turns.extend(new);
            }
            at += 1;
        }
        turns
    }

    /// The turns of a chat that can be taken back, the last one first. One in which only its agents have changed files is among them.
    pub(super) fn turns_back(&self, store: &UndoStore, chat: u64) -> Vec<TurnSummary> {
        let mut turns = store.summaries(chat);
        for agent in self.0.iter().filter(|agent| agent.by == chat) {
            if let Some(number) = agent.turn.filter(|number| turns.iter().all(|turn| turn.number != *number)) {
                turns.push(TurnSummary { number, label: agent.name.clone(), files: Vec::new(), of_agents: 0 });
            }
        }
        for turn in &mut turns {
            let mut seen: HashSet<String> = turn.files.iter().map(|file| ActiveTurn::key_of(&file.path)).collect();
            let theirs = self.turns_of(store, chat, turn.number).into_iter().skip(1);
            let files = theirs.flat_map(|(agent, number)| store.summaries(agent).into_iter().filter(move |it| it.number == number)).flat_map(|it| it.files);
            turn.of_agents = files.filter(|file| seen.insert(ActiveTurn::key_of(&file.path))).count();
        }
        turns.retain(|turn| !turn.files.is_empty() || turn.of_agents > 0);
        turns.sort_by_key(|turn| std::cmp::Reverse(turn.number));
        turns
    }
}

/// What the person wants to be taken back.
#[derive(Clone)]
pub(super) enum Back {
    /// What a chat and its agents have changed in these files.
    Files { chat: u64, paths: Vec<String> },
    /// A turn, one file of it, or one hunk of that.
    Turn { chat: u64, turn: u32, file: Option<usize>, hunk: Option<usize> },
}

/// An undo that waits for the disk.
pub(super) struct Undoing {
    pub(super) chat: u64,
    pub(super) turn: u32,
    pub(super) file: Option<usize>,
    pub(super) hunk: Option<usize>,
    pub(super) written: Receiver<Vec<Prepared>>,
}

/// One file of an undo, worked out before anything is written.
pub(super) struct PlannedUndo {
    /// The changes that are taken back: the chat that keeps each, its turn, and the place in there.
    steps: Vec<(u64, u32, usize)>,
    path: PathBuf,
    /// What to write, or `Some(None)` to delete the file. `None` leaves the disk as it is.
    disk: Option<Option<Vec<u8>>>,
    /// The open tab, with its new text when it has unsaved changes.
    tab: Option<(usize, Option<String>)>,
    /// The new text of a scene with unsaved changes, and the one it has.
    scene: Option<(String, String)>,
    /// How many folders above a file that is deleted were made for it.
    folders: usize,
    /// The new kept state when only a hunk is taken back.
    after: Option<Held>,
}

/// One change that was kept, with where it is.
struct Kept {
    chat: u64,
    turn: u32,
    at: usize,
    stored: Stored,
}

/// Files in full, one below the other, and how many more there are.
fn listed(files: &[PathBuf]) -> String {
    let mut list: Vec<String> = files.iter().take(MOST_NAMED).map(|file| file.display().to_string()).collect();
    if files.len() > MOST_NAMED {
        list.push(format!("and {} more", files.len() - MOST_NAMED));
    }
    list.join("\n")
}

/// The chats by name, and `was` or `were`.
fn names_of(fleet: &Fleet, mut chats: Vec<u64>) -> (String, &'static str) {
    chats.sort_unstable();
    chats.dedup();
    let was = if chats.len() == 1 { "was" } else { "were" };
    let mut names: Vec<String> = chats.iter().map(|id| fleet.chat(*id).map_or_else(|| "another chat".to_owned(), |chat| format!("\u{201c}{}\u{201d}", rows::named(chat)))).collect();
    names.dedup();
    (crate::words::joined(&names, "and"), was)
}

impl HexApp {
    /// The files of a chat and its agents that commands wrote while others were at work too, each with a sentence about that.
    pub(super) fn agentic_unsure(&self, whole: &Whole<'_>) -> Vec<(String, String)> {
        let family: HashSet<u64> = whole.ids().collect();
        let mut found: Vec<(String, Vec<u64>)> = Vec::new();
        for (_, change) in &whole.changes {
            let foreign = change.others.iter().copied().filter(|other| !family.contains(other));
            match found.iter_mut().find(|(path, _)| *path == change.path) {
                Some((_, others)) => others.extend(foreign),
                None => found.push((change.path.clone(), foreign.collect())),
            }
        }
        let says = |others: Vec<u64>| {
            let (who, was) = names_of(&self.agentic_state.fleet, others);
            format!("Written by a command while {who} {was} running too. Some of the changes may come from there.")
        };
        found.into_iter().filter(|(_, others)| !others.is_empty()).map(|(path, others)| (path, says(others))).collect()
    }

    /// The agent that has just changed a file, in words for the person.
    pub(in crate::app) fn agentic_who_changes(&self, path: &Path) -> Option<String> {
        /// The end of a turn may be known before the change on the disk is seen.
        const A_MOMENT_MS: u64 = 5_000;
        let root = self.primary_root();
        let now = clock_ms();
        let is_it = |change: &FileChange| paths_equal(&agent_path(root.as_deref(), &change.path), path);
        let is_now = |chat: &Chat| self.agentic_is_at_work(chat.id) || now.saturating_sub(rows::last_ms(chat)) < A_MOMENT_MS;
        let chat = self.agentic_state.fleet.chats.iter().rev().find(|chat| is_now(chat) && chat.changes.iter().any(is_it))?;
        Some(format!("The agent in \u{201c}{}\u{201d}", rows::named(chat)))
    }

    /// The same for the chat in front.
    #[cfg(test)]
    pub(in crate::app) fn agentic_unsure_test(&self) -> Vec<(String, String)> {
        let fleet = &self.agentic_state.fleet;
        fleet.selected.and_then(|id| fleet.families().whole(id).map(|whole| self.agentic_unsure(&whole))).unwrap_or_default()
    }

    /// The turns of the chat in front that can be taken back, each with how many files it changed and how many only its agents did.
    #[cfg(test)]
    pub(in crate::app) fn agentic_turns_back_test(&self) -> Vec<(u32, usize, usize)> {
        let there = self.agentic_state.fleet.selected.zip(undo_store());
        there.map_or_else(Vec::new, |(chat, store)| Started::of(&self.agentic_state.fleet).turns_back(&store, chat).iter().map(|turn| (turn.number, turn.files.len(), turn.of_agents)).collect())
    }

    /// As after a restart, when only what is kept tells the numbers of the turns.
    #[cfg(test)]
    pub(in crate::app) fn agentic_forget_numbers_test(&mut self) {
        self.agentic_state.honest.numbers.clear();
    }

    #[cfg(test)]
    pub(in crate::app) fn agentic_undo_test(&mut self, turn: u32) {
        self.agentic_undo(turn, None, None);
    }

    /// The files that the selected chat and its agents have changed, the last one first.
    pub(super) fn agentic_changed_paths(&self) -> Vec<String> {
        let fleet = &self.agentic_state.fleet;
        fleet.selected.and_then(|id| fleet.families().whole(id).map(|whole| whole.paths())).unwrap_or_default()
    }

    pub(super) fn agentic_accept(&mut self, paths: &[String]) {
        if let Some(id) = self.agentic_state.fleet.selected {
            paths.iter().for_each(|path| self.agentic_state.fleet.accept(id, path));
            self.agentic_save_chats();
        }
    }

    /// Takes back what a chat and its agents have changed in these files. Those that may be of somebody else wait for an answer.
    pub(super) fn agentic_reject(&mut self, chat: u64, paths: Vec<String>) {
        let mut others: Vec<u64> = Vec::new();
        let (unsure, certain): (Vec<String>, Vec<String>) = {
            let families = self.agentic_state.fleet.families();
            let Some(whole) = families.whole(chat) else { return };
            let family: HashSet<u64> = whole.ids().collect();
            paths.into_iter().partition(|path| {
                let of_it = whole.changes.iter().filter(|(_, change)| change.path == *path).flat_map(|(_, change)| &change.others);
                let foreign: Vec<u64> = of_it.copied().filter(|other| !family.contains(other)).collect();
                others.extend(&foreign);
                !foreign.is_empty()
            })
        };
        if !certain.is_empty() {
            self.agentic_reject_now(chat, &certain);
        }
        if !unsure.is_empty() {
            let files = unsure.iter().map(|path| self.agentic_file_path(path)).collect();
            self.agentic_ask_whose(files, others, Back::Files { chat, paths: unsure });
        }
    }

    /// Asks whether all that a chat and its agents have changed is taken back, with every path.
    pub(super) fn agentic_ask_undo(&mut self, chat: u64) {
        let families = self.agentic_state.fleet.families();
        let Some(whole) = families.whole(chat).filter(|whole| !whole.changes.is_empty()) else { return };
        let family: HashSet<u64> = whole.ids().collect();
        let paths = whole.paths();
        let is_unsure = |path: &&String| whole.changes.iter().any(|(_, change)| change.path == **path && change.others.iter().any(|other| !family.contains(other)));
        let unsure = paths.iter().filter(is_unsure).count();
        let who = format!("\u{201c}{}\u{201d}{}", rows::named(whole.chat), if whole.agents.is_empty() { "" } else { " and its agents" });
        let have = if whole.agents.is_empty() { "has" } else { "have" };
        let mut files: Vec<PathBuf> = paths.iter().map(|path| self.agentic_file_path(path)).collect();
        files.sort();
        let mut text = format!("Revert everything that {who} {have} changed? {} restored to the previous content:\n{}", if files.len() == 1 { "This file is" } else { "These files are" }, listed(&files));
        if unsure > 0 {
            let some = if unsure == files.len() { "They".to_owned() } else { format!("{unsure} of them") };
            text.push_str(&format!("\n{some} may contain changes from other chats, because commands wrote them while other agents were running."));
        }
        self.agentic_ask_first(text, files.len(), Back::Files { chat, paths });
    }

    /// Asks before something is taken back. The answer that changes nothing comes first.
    fn agentic_ask_first(&mut self, text: String, files: usize, back: Back) {
        let (leave, take) = if files == 1 { ("Keep", "Revert") } else { ("Keep", "Revert") };
        self.agentic_forget_unsure();
        self.agentic_state.honest.unsure = Some((text.clone(), back));
        let command = |id: &str| AppAction::RunCommand(id.to_owned());
        self.shell_ask_carefully(text, vec![NoticeAction::new(leave, command(LEAVE)), NoticeAction::new(take, command(TAKE_BACK))], 0, command(LEAVE));
    }

    fn agentic_reject_now(&mut self, chat: u64, paths: &[String]) {
        let wrong: Vec<String> = paths.iter().filter_map(|path| self.agentic_reject_change(chat, path).err()).collect();
        let done = match paths {
            [path] => path.clone(),
            _ => crate::words::counted(paths.len() - wrong.len(), "file"),
        };
        match &wrong[..] {
            [] => self.set_status(format!("Reverted the changes to {done}"), false),
            [why] if paths.len() == 1 => self.set_status(why.clone(), true),
            [why] => self.set_status(format!("Reverted the changes to {done}. {why}"), true),
            [why, more @ ..] => {
                let more = crate::words::counted(more.len(), "other");
                self.set_status(format!("Reverted the changes to {done}. {why} The same applies to {more}."), true);
            }
        }
    }

    /// Asks whether something is taken back that a command has written while `others` were at work.
    fn agentic_ask_whose(&mut self, mut files: Vec<PathBuf>, others: Vec<u64>, back: Back) {
        files.sort();
        files.dedup();
        let (who, was) = names_of(&self.agentic_state.fleet, others);
        let text = match &files[..] {
            [file] => format!("A command wrote {} while {who} {was} running too, so the changes may come from there. Revert it anyway?", file.display()),
            _ => format!("Commands wrote these files while {who} {was} running too, so the changes may come from there:\n{}\nRevert them anyway?", listed(&files)),
        };
        self.agentic_ask_first(text, files.len(), back);
    }

    /// The question goes, and nothing is taken back.
    pub(super) fn agentic_forget_unsure(&mut self) {
        if let Some((text, _)) = self.agentic_state.honest.unsure.take() {
            self.shell_take_back(&[text]);
        }
    }

    /// The person wants it back although it may be of somebody else.
    pub(super) fn agentic_take_back_unsure(&mut self) {
        match self.agentic_state.honest.unsure.take() {
            Some((_, Back::Files { chat, paths })) => self.agentic_reject_now(chat, &paths),
            Some((_, Back::Turn { chat, turn, file, hunk })) => self.agentic_undo_now(chat, turn, file, hunk),
            None => {}
        }
    }

    /// Puts a file back as it was before the edits of a chat and its agents to it, on disk and in its open tab.
    /// When that can't be done for certain nothing is touched, the change stays in the list, and the reason is given.
    fn agentic_reject_change(&mut self, id: u64, path: &str) -> Result<(), String> {
        let changes: Vec<(u64, FileChange)> = {
            let families = self.agentic_state.fleet.families();
            let of_it = families.whole(id).into_iter().flat_map(|whole| whole.changes).filter(|(_, change)| change.path == path);
            of_it.map(|(keeper, change)| (keeper, change.clone())).collect()
        };
        if changes.is_empty() {
            return Ok(());
        }
        // What was kept of the turns knows also what new and deleted files were.
        if let Some(done) = self.agentic_reject_by_turns(&changes, path) {
            done.map_err(|why| format!("Can't revert {path}: {why}."))?;
            self.agentic_state.fleet.take_changes(id, path);
            self.agentic_save_chats();
            return Ok(());
        }
        let edits: Vec<(String, String)> = changes.into_iter().map(|(_, change)| (change.old, change.new)).collect();
        if edits.iter().any(|(old, new)| old.is_empty() || new.is_empty()) {
            return Err(format!("Can't revert {path}: the previous content wasn't recorded. Check Source Control."));
        }
        let file = self.agentic_file_path(path);
        let loaded = read_document_file(&file).map_err(|why| format!("Can't revert {path}: {why}."))?;
        let changed_since = || format!("Can't revert {path}: the file was changed after the agent's edit. Check Source Control for the previous version.");
        let on_disk = revert_edits(&loaded.disk_text, &edits).ok_or_else(changed_since)?;
        // An open tab with unsaved changes is reverted on its own text, so that they stay.
        let tab = self.with_editor(|ed| {
            let index = ed.index_of_path(&file)?;
            let tab = ed.tab(index)?;
            if tab.is_diff() {
                return None;
            }
            let unsaved = tab
                .is_dirty()
                .then(|| (tab.document().text(), tab.document().line_ending()));
            Some((index, unsaved))
        });
        // `with_editor` takes the live widget out; put it back before any of the returns below.
        self.mount_active_editor();
        let unsaved = match &tab {
            Some((_, Some((text, ending)))) => Some((revert_edits(text, &edits).ok_or_else(changed_since)?, *ending)),
            _ => None,
        };
        let written = encode_text(&on_disk, loaded.encoding).and_then(|bytes| write_atomic(&file, &bytes));
        written.map_err(|why| format!("Can't revert {path}: {why}."))?;
        if let Some((index, _)) = tab {
            let lines = self.with_editor(|ed| {
                ed.reload_tab(index).ok()?;
                let doc = ed.tab_mut(index)?.document_mut();
                if let Some((text, ending)) = &unsaved {
                    doc.replace(text);
                    doc.set_line_ending(*ending);
                }
                Some(doc.lines().to_vec())
            });
            if let Some(lines) = lines {
                let now = self.now_ms();
                self.tools.on_document_edited(&file, lines, now);
            }
            self.mount_active_editor();
            self.tabs_dirty = true;
        }
        self.agentic_state.fleet.take_changes(id, path);
        self.agentic_save_chats();
        Ok(())
    }

    /// Takes back what the turns have changed in this file that `changes` are of. `None` when they aren't all kept or when others
    /// have a part in them, and an error when something was changed since.
    fn agentic_reject_by_turns(&mut self, changes: &[(u64, FileChange)], path: &str) -> Option<Result<(), String>> {
        let store = undo_store()?;
        let mut turns: Vec<(u64, u32)> = Vec::new();
        for (keeper, change) in changes {
            let turn = (*keeper, change.turn?);
            if !turns.contains(&turn) {
                turns.push(turn);
            }
        }
        for turn in &turns {
            // An agent in the program of its chat shares the turns with that one, and only its own part is wanted here.
            let keeps = self.agentic_state.fleet.chat(turn.0)?;
            let all = keeps.changes.iter().filter(|change| change.path == path && change.turn == Some(turn.1)).count();
            if changes.iter().filter(|(keeper, change)| (*keeper, change.turn) == (turn.0, Some(turn.1))).count() < all {
                return None;
            }
        }
        // The last one first, as each stands on the one before it.
        turns.sort_by_key(|(_, turn)| std::cmp::Reverse(*turn));
        let key = ActiveTurn::key_of(&self.agentic_file_path(path));
        let mut steps = Vec::new();
        for (chat, turn) in turns {
            let at = store.summaries(chat).into_iter().find(|it| it.number == turn)?.files.into_iter().find(|file| ActiveTurn::key_of(&file.path) == key)?.at;
            steps.push(Kept { chat, turn, at, stored: store.load(chat, turn, at)? });
        }
        let stored: Vec<&Stored> = steps.iter().map(|step| &step.stored).collect();
        let done = self.agentic_plan_undo(&stored, None).and_then(|planned| self.agentic_apply_undo(&planned));
        if done.is_ok() {
            steps.iter().for_each(|step| store.taken_back(step.chat, step.turn, vec![(step.at, None)]));
            self.agentic_state.honest.shown_turns = None;
        }
        Some(done)
    }

    /// Takes back a whole turn (`file` is `None`), one of its files or one hunk. Where anything was changed since, nothing at all is
    /// written, and where something may be of somebody else, the person is asked first.
    pub(super) fn agentic_undo(&mut self, turn: u32, file: Option<usize>, hunk: Option<usize>) {
        let Some(chat) = self.agentic_state.fleet.selected else { return };
        let Some(store) = undo_store() else { return };
        let family: HashSet<u64> = std::iter::once(chat).chain(self.agentic_state.fleet.agents_of(chat)).collect();
        let (mut files, mut others) = (Vec::new(), Vec::new());
        for step in self.agentic_kept_of(&store, chat, turn, file) {
            let foreign: Vec<u64> = step.stored.others.iter().copied().filter(|other| !family.contains(other)).collect();
            if !foreign.is_empty() {
                files.push(step.stored.path);
                others.extend(foreign);
            }
        }
        if files.is_empty() {
            self.agentic_undo_now(chat, turn, file, hunk);
        } else {
            self.agentic_ask_whose(files, others, Back::Turn { chat, turn, file, hunk });
        }
    }

    fn agentic_undo_now(&mut self, chat: u64, turn: u32, file: Option<usize>, hunk: Option<usize>) {
        if self.agentic_state.honest.undoing.is_some() {
            self.set_status("The previous undo is still running. Try again shortly.", true);
            return;
        }
        let Some((plan, unrecorded)) = self.agentic_plan_turn(chat, turn, file, hunk) else { return };
        let files: Vec<_> = plan.iter().filter_map(|it| Some((it.path.clone(), it.disk.clone()??))).collect();
        // A busy disk takes seconds until it has them, and the window doesn't wait for so long.
        let (send, written) = channel();
        let wake = self.tools.debug.waker();
        let is_here = files.is_empty()
            || std::thread::Builder::new()
                .name("agent-undo".to_owned())
                .spawn(move || {
                    let _ = send.send(Prepared::all(files));
                    if let Some(wake) = wake {
                        wake();
                    }
                })
                .is_err();
        // Without a thread it is written as it always was.
        let ready = if is_here { Some(Vec::new()) } else { written.recv_timeout(NOT_NOTICED).ok() };
        match ready {
            Some(ready) => self.agentic_undo_planned(hunk, plan, unrecorded, ready),
            None => {
                self.set_status("Undoing, waiting for the disk...", false);
                self.agentic_state.honest.undoing = Some(Undoing { chat, turn, file, hunk, written });
            }
        }
    }

    /// Once a frame: takes back what the disk has written by now.
    pub(super) fn agentic_poll_undo(&mut self) {
        let Some(undoing) = &self.agentic_state.honest.undoing else { return };
        let ready = match undoing.written.try_recv() {
            Ok(ready) => ready,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Vec::new(),
        };
        self.agentic_finish_undo(ready);
    }

    pub(super) fn agentic_finish_undo(&mut self, ready: Vec<Prepared>) {
        let Some(Undoing { chat, turn, file, hunk, .. }) = self.agentic_state.honest.undoing.take() else { return };
        // Something may have been changed since.
        if let Some((plan, unrecorded)) = self.agentic_plan_turn(chat, turn, file, hunk) {
            self.agentic_undo_planned(hunk, plan, unrecorded, ready);
        }
    }

    /// What was kept of a turn with its agents, or of one of its files.
    fn agentic_kept_of(&self, store: &UndoStore, chat: u64, turn: u32, file: Option<usize>) -> Vec<Kept> {
        let turns = match file {
            Some(_) => vec![(chat, turn)],
            None => Started::of(&self.agentic_state.fleet).turns_of(store, chat, turn),
        };
        let mut kept = Vec::new();
        for (chat, turn) in turns {
            let listed = store.files(chat, turn);
            let wanted = match file {
                Some(at) => listed.get(at).copied().into_iter().collect(),
                None => listed,
            };
            kept.extend(wanted.into_iter().filter_map(|at| Some(Kept { chat, turn, at, stored: store.load(chat, turn, at)? })));
        }
        kept
    }

    /// What an undo would write, and how many files can't be undone. `None` when nothing may be, and then the status says why.
    fn agentic_plan_turn(&mut self, chat: u64, turn: u32, file: Option<usize>, hunk: Option<usize>) -> Option<(Vec<PlannedUndo>, usize)> {
        if !self.agentic_state.turns.is_empty() {
            self.set_status("An agent is still running. Stop it or wait until it finishes.", true);
            return None;
        }
        if !self.agentic_state.honest.settling.is_empty() {
            self.set_status("Still recording the changes of the last turn. Try again shortly.", true);
            return None;
        }
        let store = undo_store()?;
        // An agent may have changed a file that its chat has changed too.
        let mut files: Vec<(String, Vec<Kept>)> = Vec::new();
        for step in self.agentic_kept_of(&store, chat, turn, file) {
            let key = ActiveTurn::key_of(&step.stored.path);
            match files.iter_mut().find(|(of, _)| *of == key) {
                Some((_, steps)) => steps.push(step),
                None => files.push((key, vec![step])),
            }
        }
        let mut plan = Vec::new();
        let mut unrecorded = 0;
        for (_, steps) in files {
            // the rest of a turn can still be taken back without the files nothing was kept of
            let is_lost = |step: &Kept| matches!(step.stored.before, undo::Before::Unknown | undo::Before::Held(Held::Large(_)));
            if hunk.is_none() && steps.iter().any(is_lost) {
                unrecorded += 1;
                continue;
            }
            let stored: Vec<&Stored> = steps.iter().map(|step| &step.stored).collect();
            match self.agentic_plan_undo(&stored, hunk) {
                Ok(planned) => plan.push(PlannedUndo { steps: steps.iter().map(|step| (step.chat, step.turn, step.at)).collect(), ..planned }),
                Err(why) => {
                    let name = stored[0].path.display();
                    self.set_status(format!("Undo canceled. {name}: {why}."), true);
                    return None;
                }
            }
        }
        if plan.is_empty() {
            self.set_status("Can't undo: the previous content of the files wasn't recorded. Use Source Control.", true);
            return None;
        }
        Some((plan, unrecorded))
    }

    /// Takes back what was planned. `ready` are the texts that the disk has already.
    fn agentic_undo_planned(&mut self, hunk: Option<usize>, plan: Vec<PlannedUndo>, unrecorded: usize, ready: Vec<Prepared>) {
        let Some(store) = undo_store() else { return };
        let count = plan.len();
        let mut undone: Vec<(u64, PathBuf)> = Vec::with_capacity(count);
        let mut back: BTreeMap<(u64, u32), Vec<(usize, Option<Held>)>> = BTreeMap::new();
        let mut stopped = None;
        self.editor.ready = ready;
        for planned in plan {
            if let Err(why) = self.agentic_apply_undo(&planned) {
                stopped = Some(format!("Undo stopped at {}: {why}", planned.path.display()));
                break;
            }
            for (chat, turn, at) in planned.steps {
                if planned.after.is_none() {
                    undone.push((chat, planned.path.clone()));
                }
                back.entry((chat, turn)).or_default().push((at, planned.after.clone()));
            }
        }
        self.editor.ready.clear();
        let chats: HashSet<u64> = back.keys().map(|(chat, _)| *chat).collect();
        for ((chat, turn), files) in back {
            store.taken_back(chat, turn, files);
        }
        // The changes in the lists of files that no kept turn holds any more.
        let root = self.primary_root();
        for chat in chats {
            let left = store.summaries(chat);
            let is_left = |path: &PathBuf| left.iter().any(|turn| turn.files.iter().any(|file| file.path == *path));
            let gone: Vec<&PathBuf> = undone.iter().filter(|(of, path)| *of == chat && !is_left(path)).map(|(_, path)| path).collect();
            if let Some(chat) = self.agentic_state.fleet.chat_mut(chat) {
                chat.changes.retain(|change| !gone.contains(&&agent_path(root.as_deref(), &change.path)));
            }
        }
        self.agentic_save_chats();
        self.agentic_state.honest.shown_turns = None;
        if let Some(why) = stopped {
            self.set_status(why, true);
            return;
        }
        let skipped = if unrecorded > 0 { format!(" {unrecorded} not recorded and unchanged.") } else { String::new() };
        let what = if hunk.is_some() { "1 change".to_owned() } else { crate::words::counted(count, "file") };
        self.set_status(format!("Reverted {what}.{skipped}"), false);
    }

    /// What taking back one file would write, or why nothing may be. With several steps, the last one comes first.
    fn agentic_plan_undo(&mut self, steps: &[&Stored], hunk: Option<usize>) -> Result<PlannedUndo, String> {
        let last = steps.first().ok_or("nothing was recorded")?;
        let path = last.path.clone();
        let back = |now: Option<Held>| -> Result<Option<Held>, &'static str> {
            steps.iter().try_fold(now, |now, step| undo::undo_text(&step.before, step.after.as_ref(), now.as_ref(), hunk))
        };
        let tab = self.with_editor(|ed| {
            let index = ed.index_of_path(&path)?;
            let tab = ed.tab(index)?;
            if tab.is_diff() {
                return None;
            }
            let unsaved = tab.is_dirty().then(|| tab.document().text());
            Some((index, unsaved))
        });
        // `with_editor` takes the live widget out; put it back before any of the returns below.
        self.mount_active_editor();
        // Text that isn't saved is undone for itself, so that the rest of it stays.
        let own_text = |text: &str| match back(Some(Held::from(text)))? {
            Some(Held::Text(text)) => Ok(text),
            _ => Err("it has unsaved changes"),
        };
        let scene = match self.engine_unsaved_text(&path) {
            Some(text) => Some((own_text(&text)?, text)),
            None => None,
        };
        let tab = match tab {
            Some((index, Some(text))) => Some((index, Some(own_text(&text)?))),
            tab => tab,
        };
        let is_open = scene.is_some() || matches!(tab, Some((_, Some(_))));
        // What was only changed there never came to the disk.
        let disk = if last.unsaved && is_open {
            None
        } else {
            let current = undo::read_held(&path).map_err(|_| "the file can't be read".to_owned())?;
            Some(back(current)?)
        };
        // As the lines ended before the first of these turns, or as they end now where nobody knows that.
        let first = steps.last().and_then(|step| step.crlf).filter(|_| hunk.is_none());
        let windows_ends = first.unwrap_or_else(|| std::fs::read(&path).is_ok_and(|bytes| bytes.windows(2).any(|pair| pair == b"\r\n")));
        let disk = match disk {
            Some(Some(Held::Text(text))) if windows_ends => Some(Some(text.replace('\n', "\r\n").into_bytes())),
            Some(Some(Held::Text(text))) => Some(Some(text.into_bytes())),
            Some(Some(Held::Raw(bytes))) => Some(Some(bytes)),
            Some(Some(Held::Large(_))) => return Err("the file was too large to record".to_owned()),
            Some(None) => Some(None),
            None => None,
        };
        let kept = match hunk {
            Some(_) => undo::undo_text(&last.before, last.after.as_ref(), last.after.as_ref(), hunk)?,
            None => None,
        };
        // the last hunk of a file takes the whole change back
        let kept = kept.filter(|text| !matches!(&last.before, undo::Before::Held(before) if before == text));
        Ok(PlannedUndo { steps: Vec::new(), path, disk, tab, scene, folders: steps.iter().map(|step| step.folders).max().unwrap_or(0), after: kept })
    }

    fn agentic_apply_undo(&mut self, planned: &PlannedUndo) -> Result<(), String> {
        let path = &planned.path;
        match &planned.disk {
            Some(None) => {
                match std::fs::remove_file(path) {
                    Err(error) if error.kind() != std::io::ErrorKind::NotFound => return Err(error.to_string()),
                    _ => {}
                }
                // The folders that the agent made for it go too, but only empty ones.
                for folder in path.ancestors().skip(1).take(planned.folders) {
                    if std::fs::remove_dir(folder).is_err() {
                        break;
                    }
                }
                return Ok(());
            }
            Some(Some(bytes)) => {
                if let Some(folder) = path.parent() {
                    std::fs::create_dir_all(folder).map_err(|error| error.to_string())?;
                }
                // the text carries its own byte order mark, when the file had one
                Prepared::put(&mut self.editor.ready, path, bytes).map_err(|error| error.to_string())?;
            }
            None => {}
        }
        if let Some((text, now)) = &planned.scene {
            self.engine_change_unsaved(path, now, text)?;
        }
        if let Some((index, unsaved)) = &planned.tab {
            let is_on_disk = planned.disk.is_some();
            let lines = self.with_editor(|ed| {
                let ending = ed.tab_mut(*index)?.document_mut().line_ending();
                if is_on_disk {
                    ed.reload_tab(*index).ok()?;
                }
                let doc = ed.tab_mut(*index)?.document_mut();
                if let Some(text) = unsaved {
                    doc.replace(text);
                    doc.set_line_ending(ending);
                }
                Some(doc.lines().to_vec())
            });
            if let Some(lines) = lines {
                let now = self.now_ms();
                self.tools.on_document_edited(path, lines, now);
            }
            self.mount_active_editor();
            self.tabs_dirty = true;
        }
        Ok(())
    }
}
