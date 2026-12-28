//! The Agentic workspace in the window: its commands, the turns that run in the background, and what the view of
//! [`crate::agentic`] shows and says.
//!
//! `Ctrl+Alt+A` shows it, `Ctrl+Alt+.` goes to the next chat that needs the person, `Ctrl+Alt+Shift+.` stops the one in front,
//! `Alt+Home` goes to its parent, `Alt+PageUp` and `Alt+PageDown` step through the chats. `Alt+1` puts the keyboard where the
//! person writes, `Alt+2` to `Alt+4` show the tabs at the right.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use horizon::desktop::DesktopClipboard;
use horizon::prelude::SceneContext;
use horizon::ui::WidgetId;
use horizon_ui::editor::AgentHint;

use super::agent_tools::SHOW_QUESTION;
use super::previews::open_external_url;
use super::shell::{NoticeAction, NoticeSeverity};
use super::timed;
use horizon::bridge::drive::Look;

use crate::agentic::calls::Calls;
use crate::agentic::driver::{self, DriverEvent, Turn, TurnRequest};
use crate::agentic::lasting::{AGAIN, About, Lasting, Question};
use crate::agentic::mentions;
use crate::agentic::model::{
    Chat, ChatState, FileChange, Fleet, Message, PermissionMode, ProviderInfo, ProviderKind,
    ProviderStatus, Role, Side, title_from,
};
use crate::agentic::models::{BY_ITSELF, Command, Known, Model, effort_name};
use crate::agentic::providers::{self, LocalCheck, LocalSetup};
use crate::agentic::receipts::{self, RunReceipt};
use crate::agentic::steps::{self, Step};
use crate::agentic::{changed, rows, saw};
use crate::agentic::undo::{self, ActiveTurn, Held, Stored, TurnSummary, UndoStore, revert_edits};
use crate::agentic::view::{
    AgenticEvent, AgenticView, QuestionRow, ViewChat, ViewFrames, ViewMessage, ViewProvider, ViewSaw, ViewSnapshot,
};
use crate::bridge::{AppAction, CommandDescriptor};
use crate::modules::ModuleId;
use crate::editor::{NOT_NOTICED, Prepared, TabId, encode_text, read_document_file, write_atomic};
use crate::tools::debug::same_debug_source;

pub(crate) mod permits;
pub(in crate::app) mod agents;
pub mod by_hand;
mod changed_scenes;
mod chats_file;
mod follows;
mod hears;
mod local_page;
mod names;
mod off;
mod programs;
mod reading;
mod settles;
mod shows;
mod skills;
mod takes_back;
mod temps;
mod waits;
pub(super) mod repair;

/// The command that opens the page of an agent's maker, with the id of the provider behind it.
const MAKER: &str = "agentic.maker.";

/// The command that puts the keyboard where the person writes.
const WRITE: &str = "agentic.write";

/// The command that puts the keyboard into the list of chats.
const CHATS: &str = "agentic.chats";

/// How often the view hears of the time that goes by, while an agent works and while none does.
const AT_WORK_MS: u64 = 5_000;
const AT_REST_MS: u64 = 60_000;
/// An answer that is being said comes to the view at most so often.
const SAYS_MS: u64 = 40;
/// Bytes of one message that the view shows. Laying out more takes longer than a frame.
const MOST_SHOWN: usize = 48 * 1024;
/// How often the chats are written while an agent works.
const SAVE_MS: u64 = 3_000;

/// The time as the chats keep it, in milliseconds since 1970. The clock of the window begins anew with each Hex.
fn clock_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |since| since.as_millis() as u64)
}

/// The most line questions waiting at once; older ones are let go.
const MOST_QUESTIONS: usize = 32;

/// A question an agent put beside a line of code.
struct PendingQuestion {
    id: u64,
    chat: u64,
    path: PathBuf,
    /// 1-based.
    line: usize,
    question: String,
    /// Given, and waiting for the agent to be free.
    answer: Option<String>,
    /// Its note in the margin was closed.
    hidden: bool,
}

/// Something that an agent says about a line, which needs no answer.
struct MarginNote {
    id: u64,
    chat: Option<u64>,
    path: PathBuf,
    /// 1-based.
    line: usize,
    text: String,
}

/// What the margin notes were last set for.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Hinted {
    tab: TabId,
    version: u64,
    revision: u64,
    count: usize,
}

/// Undo, line questions and test claims: what keeps the agents honest.
#[derive(Default)]
pub(super) struct Honesty {
    /// What the running turns have changed so far, by chat.
    pub(super) journals: HashMap<u64, ActiveTurn>,
    /// The number of the last turn of a chat.
    numbers: HashMap<u64, u32>,
    /// How far each of them is kept already.
    keeping: HashMap<u64, settles::Keeping>,
    /// What ended turns have changed, still being worked out.
    settling: HashMap<u64, Receiver<settles::Settled>>,
    /// What the person takes back, while the disk still writes it.
    undoing: Option<takes_back::Undoing>,
    /// What it isn't certain of whose it is, with the question about it.
    unsure: Option<(String, takes_back::Back)>,
    questions: Vec<PendingQuestion>,
    notes: Vec<MarginNote>,
    /// The number of the last question or note.
    next_question: u64,
    /// Moves whenever the questions or notes do.
    revision: u64,
    hinted: Option<Hinted>,
    /// Margin notes closed in the editor since the last frame.
    closed_hints: Rc<RefCell<Vec<String>>>,
    /// The last test task Hex ran to its end.
    task_run: Option<RunReceipt>,
    /// Claims waiting to hear whether files changed after the run, with the
    /// command of a run that the agent did itself.
    checks: Vec<(u64, RunReceipt, Receiver<bool>, Option<String>)>,
    /// The chat whose turns the view holds.
    shown_turns: Option<u64>,
    /// The turns of that chat, while another thread still looks for them.
    looks_for_turns: reading::Reading<Vec<TurnSummary>>,
    shown_revision: u64,
}

/// Per-instance state of the Agentic workspace.
#[derive(Default)]
pub(super) struct AgenticState {
    pub(super) fleet: Fleet,
    /// The tab of the column at the right.
    side: Side,
    /// The workspace is showing instead of Dawn.
    active: bool,
    status_hairline_before: Option<bool>,
    pub(super) providers: Vec<ProviderInfo>,
    pub(super) looked: bool,
    /// The programs that are being looked for.
    found: Option<Receiver<Vec<ProviderInfo>>>,
    versions: Option<Receiver<(ProviderKind, String)>>,
    turns: HashMap<u64, Turn>,
    /// The programs that stay with their chats.
    pub(super) programs: HashMap<u64, Lasting>,
    /// The chats whose programs were started ahead since the last message, so that one which can't begin isn't started with
    /// each letter.
    ahead: HashSet<u64>,
    /// What the person allowed the programs for the rest of a chat.
    allowed: HashMap<u64, Vec<About>>,
    /// The commands that they may run in a project without asking, for good.
    commands: Option<crate::trust_record::Record>,
    widget: Option<WidgetId>,
    local: local_page::Local,
    scenes: changed_scenes::ChangedScenes,
    follows: follows::Follows,
    /// When the view was last given something, by the clock of the window.
    shown_ms: u64,
    /// How much the agents are to think, in the word of their programs. Empty leaves it to them.
    effort: String,
    /// What the programs offer.
    models: Known,
    /// The commands of their own that they know, as they said it since this Hex was started.
    offered: HashMap<ProviderKind, Vec<Command>>,
    names: names::Search,
    fleet_hidden: bool,
    data_size: Option<Receiver<u64>>,
    pub(super) default_provider: Option<ProviderKind>,
    /// How often agents called a tool of Hex.
    harness_calls: usize,
    limits_loaded: bool,
    file: chats_file::ChatsFile,
    /// The chats aren't in the file as they are now.
    unsaved: bool,
    saved_ms: u64,
    pub(super) dirty: bool,
    /// Only the answer that is being said has become longer.
    says_more: bool,
    clipboard: Vec<String>,
    /// Floating diagnostics modal lines (replaces dumping raw paths into the chat transcript).
    diagnostics: Option<(String, Vec<String>)>,
    pub(super) honest: Honesty,
    repairs: repair::Repairs,
    /// Who makes the calls of tools of Hex in the turns that run, by chat.
    pub(in crate::app) calls: HashMap<u64, Calls>,
    /// What was deleted last.
    removed: Option<agents::Removed>,
    /// Where the programs of the chats put their temporary files.
    temps: HashMap<u64, tempfile::TempDir>,
    pub(super) waits: waits::Waits,
    /// How many of the messages that wait in a chat were written while it was being stopped. They are the first ones.
    after_stop: HashMap<u64, usize>,
}

impl std::fmt::Debug for AgenticState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AgenticState")
            .field("active", &self.active)
            .finish_non_exhaustive()
    }
}

/// The times of a frame in words, with when they were measured above them.
fn shown_frames(frames: &saw::Frames, now: u64) -> ViewFrames {
    let is_again = frames.rows.iter().any(|(_, times)| times[0].is_some());
    let head = (format!("{}, ms", frames.says), [if is_again { "Before" } else { "" }.to_owned(), rows::clock(frames.at_ms, now)]);
    let times = frames.rows.iter().map(|(name, times)| (name.clone(), times.map(|ms| ms.map(|ms| format!("{ms:.1}")).unwrap_or_default())));
    // Two runs are never the same, so only what somebody could notice counts.
    let is_slower = matches!(frames.rows.last(), Some((_, [Some(before), Some(now)])) if *now > before * 1.05);
    ViewFrames { rows: std::iter::once(head).chain(times).collect(), is_slower }
}

/// The commands of the workspace for menus and the palette (C# `agents.*`, `noon.*`).
pub(super) fn agentic_commands() -> Vec<CommandDescriptor> {
    fn cmd(id: &'static str, label: &'static str, shortcut: &'static str) -> CommandDescriptor {
        CommandDescriptor {
            id,
            label,
            category: "Agents",
            shortcut,
            action: AppAction::RunCommand(id.into()),
        }
    }
    vec![
        cmd(
            "agentic.toggle",
            "Agents: Show Agents or Code",
            "Ctrl+Alt+A",
        ),
        cmd("agents.new", "Agents: New Chat", ""),
        cmd(
            "agentic.next_needing_me",
            "Agents: Next Chat That Needs Me",
            "Ctrl+Alt+.",
        ),
        cmd("agentic.stop", "Agents: Stop", "Ctrl+Alt+Shift+."),
        cmd(repair::REPAIR, "Agents: Repair the Game That Stopped", ""),
        cmd(repair::ALWAYS, "Agents: Repair Games of This Project by Itself or Ask First", ""),
        cmd(permits::ASK_AGAIN, "Agents: Ask Again Before Commands in This Project", ""),
        cmd("agentic.parent", "Agents: Go to Parent Chat", "Alt+Home"),
        cmd("agentic.previous", "Agents: Previous Chat", "Alt+PageUp"),
        cmd("agentic.next", "Agents: Next Chat", "Alt+PageDown"),
        cmd(CHATS, "Agents: Go to the Chats", "Alt+0"),
        cmd(agents::BRING_BACK, "Agents: Bring Back the Chats Deleted Last", ""),
        cmd(WRITE, "Agents: Write to the Agent", "Alt+1"),
        cmd(Side::Changes.command(), "Agents: Changes", "Alt+2"),
        cmd(Side::Plan.command(), "Agents: Plan", "Alt+3"),
        cmd(Side::Agents.command(), "Agents: Agents of This Chat", "Alt+4"),
        cmd(
            "agentic.connect",
            "Agents: Show How to Connect Claude Code (MCP)",
            "",
        ),
        cmd(skills::ADD, "Agents: Add Agent Skills to Project", ""),
    ]
}

impl super::HexApp {
    /// The llama.cpp setup of the settings: the server and the model Local AI keeps, the port and
    /// the flags it starts with.
    pub(super) fn agentic_local_setup(&self) -> LocalSetup {
        let s = self.settings.borrow();
        let server = s.llamacpp_server.trim();
        LocalSetup {
            model: s.llamacpp_model.trim().to_owned(),
            server: (!server.is_empty()).then(|| PathBuf::from(server)),
            port: u16::try_from(s.llamacpp_port)
                .ok()
                .filter(|p| *p > 0)
                .unwrap_or(providers::LLAMA_PORT),
            alias: s.llamacpp_alias.clone(),
            context: u32::try_from(s.llamacpp_context).unwrap_or(0),
            offload: s.llamacpp_offload.clone(),
            extra_args: s.llamacpp_extra_args.clone(),
        }
    }

    /// Whether the workspace is showing in place of Dawn.
    pub(super) fn agentic_is_active(&self) -> bool {
        self.agentic_state.active
    }

    /// How things stand with the agents, for their menu.
    pub(super) fn agentic_menu_state(&self) -> crate::menus::AgentState {
        let state = &self.agentic_state;
        crate::menus::AgentState {
            is_off: !self.module_enabled(ModuleId::Agentic),
            // Before the first look nobody knows, and the menu doesn't say that there is none.
            is_set_up: !state.looked || state.providers.iter().any(|provider| provider.status.is_ready()),
            is_running: state.fleet.chats.iter().any(|chat| chat.is_running()),
            has_chats: !state.fleet.chats.is_empty(),
            side: state.side,
        }
    }

    /// The widget when it was mounted.
    pub(super) fn agentic_state_widget(&self) -> Option<WidgetId> {
        self.agentic_state.widget
    }

    /// Mounts the widget when it is not, and gives its id.
    pub(super) fn agentic_mount(&mut self) -> WidgetId {
        if let Some(id) = self.agentic_state.widget {
            return id;
        }
        let view = AgenticView::new();
        let id = self.ui.add(view);
        self.agentic_state.widget = Some(id);
        self.agentic_state.dirty = true;
        id
    }

    /// Dawn <-> Agentic.
    pub(super) fn agentic_set_active(&mut self, on: bool) {
        if self.agentic_state.active == on {
            return;
        }
        if on && !self.module_enabled(ModuleId::Agentic) {
            self.set_status(self.module_off_says(ModuleId::Agentic), true);
            return;
        }
        self.agentic_state.active = on;
        if let Some(bar) = self
            .status_bar
            .and_then(|id| self.ui.get_mut::<horizon::ui::panels::StatusBar>(id))
        {
            if on {
                self.agentic_state.status_hairline_before = Some(bar.hairline);
                bar.hairline = false;
            } else if let Some(hairline) = self.agentic_state.status_hairline_before.take() {
                bar.hairline = hairline;
            }
        }
        if on {
            let id = self.agentic_mount();
            self.agentic_look_for_providers();
            if let Some(view) = self.ui.get_mut::<AgenticView>(id) {
                view.focus_composer();
            }
            self.ui.set_visible(id, true);
            self.ui.set_focus(Some(id));
        }
        self.ui.request_redraw();
        self.agentic_state.dirty = true;
    }

    /// Looks for the programs of the agents. That asks for thousands of files and waits for an answer from a port, so a thread does it.
    fn agentic_look_for_providers(&mut self) {
        if !self.module_enabled(ModuleId::Agentic) || std::mem::replace(&mut self.agentic_state.looked, true) {
            return;
        }
        let (setup, wake) = (self.agentic_local_setup(), self.tools.debug.waker());
        let (send, found) = channel();
        std::thread::spawn(move || {
            // Hex may be gone by then.
            let _ = send.send(providers::discover(&setup));
            if let Some(wake) = wake {
                wake();
            }
        });
        self.agentic_state.found = Some(found);
        self.agentic_state.providers = ProviderKind::ALL.map(ProviderInfo::checking).to_vec();
    }

    /// The same for somebody who has to know now which there are.
    fn agentic_know_providers(&mut self) {
        self.agentic_look_for_providers();
        self.agentic_wait_for_providers();
    }

    /// Waits until the programs are found, if they are being looked for.
    fn agentic_wait_for_providers(&mut self) {
        if let Some(found) = self.agentic_state.found.take().and_then(|found| found.recv().ok()) {
            self.agentic_has_found(found);
        }
    }

    fn agentic_has_found(&mut self, found: Vec<ProviderInfo>) {
        let programs: Vec<_> = found.iter().filter(|info| info.kind != ProviderKind::Local).filter_map(|info| Some((info.kind, info.program.clone()?))).collect();
        let state = &mut self.agentic_state;
        state.versions = Some(providers::probe_versions(&programs));
        state.default_provider = state.default_provider.or_else(|| found.iter().find(|info| info.status.is_ready()).map(|info| info.kind));
        state.providers = found;
        state.dirty = true;
    }

    pub(super) fn agentic_handle_command(&mut self, cmd: &str) -> bool {
        if self.ai_command_off(cmd) == Some(ModuleId::Agentic) {
            self.set_status(self.module_off_says(ModuleId::Agentic), true);
            return true;
        }
        match cmd {
            "agentic.toggle" => {
                let on = !self.agentic_state.active;
                self.agentic_set_active(on);
            }
            "agents.new" => {
                self.agentic_set_active(true);
                self.agentic_new_chat();
            }
            "agentic.next_needing_me" => {
                self.agentic_set_active(true);
                match self.agentic_state.fleet.next_needing_me() {
                    Some(id) => self.agentic_select(id),
                    None => self.set_status("No chat needs you", false),
                }
            }
            "agentic.stop" => self.agentic_stop_selected(),
            "agentic.parent" => {
                // The one that an agent works for, or the one that a chat is a copy of.
                let above = |chat: &Chat| chat.helper.as_ref().map(|helper| helper.of).or(chat.parent);
                let parent = self.agentic_state.fleet.selected_chat().and_then(above);
                if let Some(parent) = parent {
                    self.agentic_select(parent);
                }
            }
            "agentic.previous" | "agentic.next" => {
                let step = if cmd == "agentic.next" { 1 } else { -1 };
                if let Some(id) = self.agentic_state.fleet.step(step) {
                    self.agentic_select(id);
                }
            }
            "agentic.connect" => self.agentic_say_connect(),
            skills::ADD => self.agentic_add_skills(),
            permits::ASK_AGAIN => self.agentic_ask_again(),
            takes_back::TAKE_BACK => self.agentic_take_back_unsure(),
            takes_back::LEAVE => self.agentic_forget_unsure(),
            agents::BRING_BACK => self.agentic_bring_back(),
            CHATS => {
                self.agentic_set_active(true);
                self.agentic_with_view(AgenticView::go_to_chats);
            }
            repair if self.agentic_repair_command(repair) => {}
            page if page.starts_with(MAKER) => {
                let maker = ProviderKind::from_id(&page[MAKER.len()..]).and_then(ProviderKind::maker);
                if let Some(Err(why)) = maker.map(|(_, page)| open_external_url(page)) {
                    self.set_status(format!("The page can't be opened: {why}"), true);
                }
            }
            program if program.starts_with(programs::SIGN_IN) => {
                if let Some(kind) = ProviderKind::from_id(&program[programs::SIGN_IN.len()..]) {
                    self.agentic_open_program(kind);
                }
            }
            question if question.starts_with(SHOW_QUESTION) => self.agent_tools_show_question(&question[SHOW_QUESTION.len()..]),
            WRITE => {
                self.agentic_set_active(true);
                self.agentic_with_view(AgenticView::focus_composer);
            }
            other => {
                let Some(side) = Side::ALL.into_iter().find(|side| side.command() == other) else {
                    return false;
                };
                self.agentic_set_active(true);
                self.agentic_with_view(|view| view.show_side(side));
            }
        }
        true
    }

    fn agentic_with_view(&mut self, does: impl FnOnce(&mut AgenticView)) {
        if let Some(view) = self.agentic_state.widget.and_then(|id| self.ui.get_mut::<AgenticView>(id)) {
            does(view);
            self.ui.request_redraw();
        }
    }

    fn agentic_new_chat(&mut self) {
        self.agentic_wait_for_providers();
        let now = clock_ms();
        let provider = self
            .agentic_state
            .default_provider
            .unwrap_or(ProviderKind::Local);
        self.agentic_state.fleet.new_chat(provider, now);
        self.agentic_state.dirty = true;
        self.agentic_save_chats();
    }

    /// Shows the workspace with this chat in front.
    pub(super) fn agentic_show_chat(&mut self, id: u64) {
        self.agentic_set_active(true);
        self.agentic_select(id);
    }

    fn agentic_select(&mut self, id: u64) {
        let state = &mut self.agentic_state;
        if state.fleet.chat(id).is_none() {
            return;
        }
        state.fleet.selected = Some(id);
        if let Some(chat) = state.fleet.chat_mut(id) {
            chat.unread = 0;
        }
        state.dirty = true;
    }

    fn agentic_stop_selected(&mut self) {
        if let Some(id) = self.agentic_state.fleet.selected {
            self.agentic_stop(id);
        }
    }

    /// Stops a chat, or an agent, with everybody who works for it.
    pub(super) fn agentic_stop(&mut self, id: u64) {
        let state = &mut self.agentic_state;
        let (mut is_stopping, mut is_at_work) = (false, false);
        for id in std::iter::once(id).chain(state.fleet.agents_of(id)) {
            let program = state.fleet.program_of(id);
            let Some(chat) = state.fleet.chat_mut(id).filter(|chat| chat.is_running()) else { continue };
            is_at_work = true;
            if chat.lacks.take().is_some() {
                chat.state = ChatState::Stopped;
                is_stopping = true;
                continue;
            }
            let inside = chat.helper.as_ref().and_then(|helper| helper.inside.clone());
            is_stopping |= match (state.turns.get_mut(&program), inside) {
                (Some(turn), None) => {
                    turn.stop();
                    chat.state = ChatState::Stopped;
                    true
                }
                // Its program says when it has stopped.
                (Some(turn), Some(name)) => turn.to_helper(&name, None),
                (None, _) => false,
            };
        }
        if is_stopping {
            state.dirty = true;
            self.set_status("Stopping the agent", false);
        } else if is_at_work {
            self.set_status("This agent can only be stopped with its chat", true);
        }
    }

    /// Takes a chat out of the list with everybody who works for it, and ends what still runs.
    pub(super) fn agentic_close(&mut self, id: u64) {
        let family: Vec<u64> = std::iter::once(id).chain(self.agentic_state.fleet.agents_of(id)).collect();
        if self.agentic_state.fleet.chat(id).is_some_and(|chat| chat.is_inside() && chat.is_running()) {
            self.agentic_stop(id);
        }
        for id in &family {
            if let Some(turn) = self.agentic_state.turns.remove(id) {
                turn.stop();
            }
            self.agent_tools_turn_ended(*id);
            self.agent_tools_agent_ended(*id);
            self.agentic_end_program(*id);
            self.agentic_state.allowed.remove(id);
            self.agentic_state.calls.remove(id);
        }
        self.agentic_state.fleet.remove(id);
        for id in &family {
            self.agentic_state.after_stop.remove(id);
        }
        for id in family {
            self.agentic_forget_chat(id);
        }
        self.agentic_save_chats();
    }

    /// "Agent systems...": every agent system, whether it is there, and how Hex serves them.
    /// Shown in a dismissible floating card instead of polluting the active chat transcript.
    fn agentic_show_systems(&mut self) {
        self.agentic_know_providers();
        let mut lines = Vec::new();
        let local = self.agentic_local_setup();
        for p in &self.agentic_state.providers {
            let mut line = format!("{}: {}", p.row_title(), p.status.word());
            match &p.status {
                ProviderStatus::Missing(why) => line.push_str(&format!(" — {why}")),
                _ => {
                    if let Some(program) = &p.program {
                        line.push_str(&format!(" ({})", program.display()));
                    }
                    if p.kind == ProviderKind::Local {
                        line.push_str(&format!(", model {}, port {}", local.model, local.port));
                    }
                }
            }
            lines.push(line);
        }
        if let Some(hint) = self.agent_tools_connect_hint() {
            lines.push(format!("Tools of Hex: each agent that Hex starts has them. For another one: {hint}"));
        }
        lines.push(
            "Local AI: Set Up llama.cpp... (ai.setup_llamacpp) picks the llama-server and model."
                .to_owned(),
        );
        self.agentic_state.diagnostics = Some(("Agent Systems".to_owned(), lines));
        self.agentic_state.dirty = true;
    }

    /// The count of what the agents did through Hex, and how to give the tools to one that Hex didn't start.
    fn agentic_show_harness(&mut self) {
        let calls = self.agentic_state.harness_calls;
        let mut lines = vec![if calls == 0 {
            "No agent has used a tool of Hex yet.".to_owned()
        } else {
            format!("Agents have used the tools of Hex {} so far.", crate::words::counted(calls, "time"))
        }];
        lines.extend(self.agent_tools_connect_hint());
        self.agentic_state.diagnostics = Some(("Tools of Hex".to_owned(), lines));
        self.agentic_state.dirty = true;
    }

    /// "Agent Data": opens the data folder and says how large it is once counted.
    fn agentic_open_data(&mut self) {
        let Some(dir) = super::session::rust_hex_data_dir().map(|data| data.join("agents")) else {
            self.set_status("Hex has no data folder to open.", true);
            return;
        };
        if let Err(e) = std::fs::create_dir_all(&dir).and_then(|()| open_in_shell(&dir)) {
            self.set_status(format!("Couldn't open the folder: {e}"), true);
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        let counted = dir.clone();
        let _ = std::thread::Builder::new()
            .name("agent-data-size".to_owned())
            .spawn(move || {
                let _ = tx.send(folder_size(&counted, 0));
            });
        self.agentic_state.data_size = Some(rx);
        self.set_status(format!("Agent data: counting… {}", dir.display()), false);
    }

    fn agentic_poll_data_size(&mut self) {
        let Some(rx) = self.agentic_state.data_size.as_ref() else {
            return;
        };
        if let Ok(bytes) = rx.try_recv() {
            self.agentic_state.data_size = None;
            self.set_status(format!("Agent data: {}", human_size(bytes)), false);
        }
    }

    fn agentic_say_connect(&mut self) {
        let Some(hint) = self.agent_tools_connect_hint() else { return };
        self.agentic_state.dirty = true;
        self.set_status(hint, false);
    }

    /// Once a frame: providers, running turns and the widget's events.
    pub(super) fn agentic_poll(&mut self, c: &mut SceneContext<'_>) {
        let has_agents = self.module_enabled(ModuleId::Agentic);
        // AI Edit writes with the model on this computer also where nobody wants agents.
        if has_agents || self.module_enabled(ModuleId::LocalAi) {
            self.agentic_poll_local(c);
        }
        if !has_agents {
            if self.agentic_is_ending() {
                self.agentic_poll_last(c);
            }
            return;
        }
        self.agentic_ensure_limits_loaded();
        self.agentic_poll_versions();
        self.agentic_poll_data_size();
        self.agentic_poll_turns();
        timed("what a turn has changed", "settle", || self.agentic_poll_settled());
        if timed("the agents that wait", "look after", || self.agentic_poll_waits()) {
            c.commands.request_redraw_after(Duration::from_secs(1));
        }
        timed("the agents of a chat", "follow", || self.agentic_poll_agents());
        self.agentic_poll_undo();
        timed("the turns", "keep", || self.agentic_keep_turns());
        timed("the chats", "save", || self.agentic_save_meanwhile(c));
        self.agent_tools_tell();
        self.agent_tools_cards();
        self.agentic_look_after_repair();
        self.agent_tools_shut();
        if !self.agentic_state.programs.is_empty() {
            // Programs without work are ended after a while, also when nobody touches the window.
            c.commands.request_redraw_after(Duration::from_secs(60));
        }
        if self.agentic_poll_claims() {
            c.request_redraw();
        }
        timed("the notes in the code", "show", || self.agentic_sync_hints());
        if self.agentic_state.widget.is_none() || !self.agentic_state.active {
            return;
        }
        timed("a click in a chat", "do", || self.agentic_handle_view_events());
        timed("the program of a chat", "start", || self.agentic_start_ahead());
        self.agentic_poll_names();
        // How long something has worked stands in the view, so it hears of it also when nothing else happens.
        let every = if self.agentic_state.turns.is_empty() { AT_REST_MS } else { AT_WORK_MS };
        let shown_for = self.now_ms().saturating_sub(self.agentic_state.shown_ms);
        self.agentic_state.dirty |= timed("the changed scenes", "follow", || self.agentic_poll_scenes());
        self.agentic_state.dirty |= shown_for >= every || self.agentic_state.says_more && shown_for >= SAYS_MS;
        if self.agentic_state.says_more && !self.agentic_state.dirty {
            c.commands.request_redraw_after(Duration::from_millis(SAYS_MS - shown_for));
        }
        c.commands.request_redraw_after(Duration::from_millis(every));
        if timed("the turns of a chat", "show", || self.agentic_push_honesty()) {
            self.ui.request_redraw();
            c.request_redraw();
        }
        for text in std::mem::take(&mut self.agentic_state.clipboard) {
            c.commands.copy_text(text);
        }
        if self.agentic_state.dirty {
            timed("the chats", "show", || self.agentic_push_snapshot());
            (self.agentic_state.dirty, self.agentic_state.says_more) = (false, false);
            self.agentic_state.shown_ms = self.now_ms();
            self.ui.request_redraw();
            c.request_redraw();
        }
        timed("the view of the agents", "follow", || self.agentic_follow(c));
    }

    fn agentic_poll_versions(&mut self) {
        match self.agentic_state.found.as_ref().map(Receiver::try_recv) {
            Some(Ok(found)) => {
                self.agentic_state.found = None;
                self.agentic_has_found(found);
            }
            Some(Err(TryRecvError::Disconnected)) => self.agentic_state.found = None,
            Some(Err(TryRecvError::Empty)) | None => {}
        }
        let Some(rx) = self.agentic_state.versions.as_ref() else {
            return;
        };
        let mut found = Vec::new();
        while let Ok(item) = rx.try_recv() {
            found.push(item);
        }
        for (kind, version) in found {
            if let Some(p) = self
                .agentic_state
                .providers
                .iter_mut()
                .find(|p| p.kind == kind)
            {
                p.version = Some(version);
                self.agentic_state.dirty = true;
            }
        }
    }

    /// Counts calls that agents made.
    pub(super) fn agentic_count_calls(&mut self, calls: usize) {
        self.agentic_state.harness_calls += calls;
        self.agentic_state.dirty = true;
        self.agentic_save_limits();
    }

    fn agentic_handle_view_events(&mut self) {
        let Some(id) = self.agentic_state.widget else {
            return;
        };
        let events = match self.ui.get_mut::<AgenticView>(id) {
            Some(view) => view.take_events(),
            None => return,
        };
        for event in events {
            self.agentic_handle_event(event);
        }
    }

    fn agentic_handle_event(&mut self, event: AgenticEvent) {
        self.agentic_state.dirty = true;
        match event {
            AgenticEvent::NewChat => self.agentic_new_chat(),
            AgenticEvent::SelectChat(id) => self.agentic_select(id),
            AgenticEvent::CloseChats(ids) => self.agentic_delete(&ids),
            AgenticEvent::StopChats(ids) => self.agentic_stop_agents(&ids),
            AgenticEvent::StopAgents(id) => {
                let agents = self.agentic_state.fleet.agents_of(id);
                self.agentic_stop_agents(&agents);
            }
            AgenticEvent::TryAgain(id) => self.agentic_try_again(id),
            AgenticEvent::ShowChanges(id) => {
                self.agentic_select(id);
                self.agentic_state.side = Side::Changes;
            }
            AgenticEvent::UndoChat(id) => self.agentic_ask_undo(id),
            AgenticEvent::CopyAnswers(ids) => self.agentic_copy_answers(&ids),
            AgenticEvent::CopyTask(id) => self.agentic_copy_task(id),
            AgenticEvent::RenameChat(id, title) => {
                if let Some(chat) = self.agentic_state.fleet.chat_mut(id) {
                    chat.title = title;
                    self.agentic_save_chats();
                }
            }
            AgenticEvent::DuplicateChat(id) => self.agentic_fork_chat(id, None),
            AgenticEvent::CopyTranscript(id) => self.agentic_copy_transcript(id),
            AgenticEvent::ClearChat(id) => {
                if !self.agentic_state.turns.contains_key(&id)
                    && let Some(chat) = self.agentic_state.fleet.chat_mut(id)
                {
                    chat.messages.clear();
                    chat.plan.clear();
                    chat.changes.clear();
                    chat.queued.clear();
                    (chat.accepted, chat.worked_ms) = ([0; 3], 0);
                    chat.session = None;
                    chat.unread = 0;
                    chat.state = ChatState::Idle;
                    self.agentic_end_program(id);
                    self.agentic_state.allowed.remove(&id);
                    self.agentic_forget_chat(id);
                    self.agentic_forget_kept(id);
                    self.agentic_save_chats();
                }
            }
            AgenticEvent::RetryFrom { chat, message } => {
                self.agentic_fork_chat(chat, Some(message))
            }
            AgenticEvent::PasteComposer => match DesktopClipboard::new().read_text() {
                Ok(text) => self.agentic_with_view(|view| view.paste_composer(&text)),
                Err(_) => self.set_status("No clipboard text available", true),
            },
            AgenticEvent::Filter(text) => self.agentic_state.fleet.filter = text,
            AgenticEvent::Send(text) => self.agentic_send(text),
            AgenticEvent::SendLater(text) => self.agentic_send_later(text),
            AgenticEvent::TakeBack(at) => self.agentic_take_from_queue(at),
            AgenticEvent::Answer { question, answer } => self.agent_tools_answer(question, Some(answer)),
            AgenticEvent::Retry => self.agentic_retry_last(),
            AgenticEvent::ProviderDetail(kind) => {
                if kind == ProviderKind::Local {
                    self.agentic_open_local_page();
                }
            }
            AgenticEvent::ToggleFleet => {
                self.agentic_state.fleet_hidden = !self.agentic_state.fleet_hidden
            }
            AgenticEvent::Stop => self.agentic_stop_selected(),
            AgenticEvent::Side(side) => self.agentic_state.side = side,
            AgenticEvent::Repairs => {
                self.agentic_repair_command(repair::ALWAYS);
            }
            AgenticEvent::Follow => self.agentic_switch_following(),
            AgenticEvent::PickProvider(kind) => self.agentic_pick_provider(kind),
            AgenticEvent::PickModel(model) => {
                if let Some(id) = self.agentic_state.fleet.selected
                    && let Some(chat) = self.agentic_state.fleet.chat_mut(id)
                {
                    chat.model = model;
                    self.agentic_save_chats();
                }
            }
            AgenticEvent::PickEffort(idx) => {
                self.agentic_state.effort = self.agentic_efforts().1.into_iter().nth(idx).unwrap_or_default();
            }
            AgenticEvent::PickMode(mode) => {
                if let Some(id) = self.agentic_state.fleet.selected {
                    self.agentic_state.fleet.set_mode(id, mode);
                    self.agentic_save_chats();
                }
            }
            AgenticEvent::AcceptChange(path) => {
                self.agentic_accept(std::slice::from_ref(&path));
                self.set_status(format!("Kept the changes to {path}"), false);
            }
            AgenticEvent::RejectChange(path) => {
                if let Some(id) = self.agentic_state.fleet.selected {
                    self.agentic_reject(id, vec![path]);
                }
            }
            AgenticEvent::AcceptAll => {
                let paths = self.agentic_changed_paths();
                self.agentic_accept(&paths);
                self.set_status(format!("Kept the changes to {}", crate::words::counted(paths.len(), "file")), false);
            }
            AgenticEvent::RejectAll => {
                if let Some(id) = self.agentic_state.fleet.selected {
                    self.agentic_reject(id, self.agentic_changed_paths());
                }
            }
            AgenticEvent::DismissDiagnostics => {
                self.agentic_state.diagnostics = None;
            }
            AgenticEvent::AgentSystems => self.agentic_show_systems(),
            AgenticEvent::HarnessCalls => self.agentic_show_harness(),
            AgenticEvent::AgentData => self.agentic_open_data(),
            AgenticEvent::AttachFile => self.queue.push(AppAction::OpenFileDialog),
            AgenticEvent::AttachContext => self.agentic_attach_active_file(),
            AgenticEvent::LookUp(asked) => self.agentic_look_up(asked),
            AgenticEvent::OpenSettings => self
                .queue
                .push(AppAction::RunCommand("settings.open".into())),
            AgenticEvent::OpenFile(path) => {
                let path = self.agentic_file_path(&path);
                self.queue.push(AppAction::OpenFile(path));
            }
            AgenticEvent::OpenNamed(named) => {
                let path = self.agentic_file_path(&named.path);
                let shows_scene = named.is_entity && self.engine_open_at(&path, named.line.unwrap_or(0));
                match named.line {
                    _ if shows_scene => {}
                    Some(line) => self.queue.push(AppAction::OpenFileAt { path, line, column: 0 }),
                    None => self.queue.push(AppAction::OpenFile(path)),
                }
            }
            AgenticEvent::LookFrom(look) => {
                let scene = self.agentic_file_path(&look.scene);
                let from = steps::LookFrom::numbers(look.from.as_ref());
                let at = steps::LookFrom::numbers(look.at.as_ref()).try_into().ok();
                let from = Some(from).filter(|from| !from.is_empty());
                if from.is_none() && look.entity.is_none() {
                    // It was made with the camera of the scene.
                    self.engine_open_at(&scene, 0);
                } else {
                    self.engine_look_as(&scene, &Look { from, at, entity: look.entity, ..Look::default() });
                }
            }
            AgenticEvent::UndoTurn(turn) => self.agentic_undo(turn, None, None),
            AgenticEvent::UndoFile { turn, file } => self.agentic_undo(turn, Some(file), None),
            AgenticEvent::UndoHunk { turn, file, hunk } => {
                self.agentic_undo(turn, Some(file), Some(hunk));
            }
            AgenticEvent::AnswerQuestion { id, answer } => self.agentic_answer(id, answer),
            AgenticEvent::OpenQuestion(id) => {
                let found = self
                    .agentic_state
                    .honest
                    .questions
                    .iter()
                    .find(|q| q.id == id)
                    .map(|q| (q.path.clone(), q.line));
                if let Some((path, line)) = found {
                    self.queue.push(AppAction::OpenFileAt {
                        path,
                        line: line.saturating_sub(1),
                        column: 0,
                    });
                }
            }
        }
    }

    /// Where a file an agent named is: agents run in the first folder of the workspace.
    fn agentic_file_path(&self, path: &str) -> PathBuf {
        agent_path(self.primary_root().as_deref(), path)
    }

    /// Another agent. One that has already said something stays with its chat, and the new one gets a chat of its own.
    fn agentic_pick_provider(&mut self, kind: ProviderKind) {
        self.agentic_state.default_provider = Some(kind);
        let Some(chat) = self.agentic_state.fleet.selected.and_then(|id| self.agentic_state.fleet.chat_mut(id)) else { return };
        if chat.messages.is_empty() {
            chat.provider = kind;
            chat.model.clear();
            if !chat.mode.is_for(kind) {
                chat.mode = PermissionMode::default();
            }
        } else if chat.provider != kind {
            self.agentic_new_chat();
        }
    }

    /// Finds where the changes of a chat stand in the files now, for the numbers in front of their lines.
    fn agentic_find_lines(&mut self, id: u64) {
        let root = self.primary_root();
        let Some(chat) = self.agentic_state.fleet.chat_mut(id) else { return };
        let mut texts: HashMap<PathBuf, Option<String>> = HashMap::new();
        for change in &mut chat.changes {
            let path = agent_path(root.as_deref(), &change.path);
            let text = texts.entry(path).or_insert_with_key(|path| undo::read_text(path).ok().flatten());
            change.line = text.as_ref().and_then(|text| changed::line_in(text, &change.new));
        }
    }

    /// What waits for the end of a turn, once it is known what the turn has changed: the answers and messages for the agent, and
    /// what it claims about the tests.
    fn agentic_turn_settled(&mut self, id: u64) {
        self.agentic_find_lines(id);
        self.agentic_check_claim(id);
        self.agentic_send_answers(id);
        self.agentic_send_queued(id);
        if !self.agentic_state.turns.contains_key(&id) {
            self.agentic_repair_turn_ended(id);
        }
    }

    /// Forgets the questions and notes of a chat, and what it has claimed.
    fn agentic_forget_chat(&mut self, id: u64) {
        let honest = &mut self.agentic_state.honest;
        honest.journals.remove(&id);
        honest.keeping.remove(&id);
        honest.questions.retain(|q| q.chat != id);
        honest.notes.retain(|note| note.chat != Some(id));
        honest.checks.retain(|check| check.0 != id);
        honest.revision += 1;
        honest.shown_turns = None;
    }

    /// Puts a question of an agent beside a line. `chat` is the one that asks, a program from elsewhere asks in the chat
    /// in front. `false` when there is none.
    pub(super) fn agentic_question_asked(&mut self, chat: Option<u64>, path: PathBuf, line: usize, question: String) -> bool {
        let Some(chat) = chat.or(self.agentic_state.fleet.selected) else {
            return false;
        };
        let name = path
            .file_name()
            .map_or_else(String::new, |name| name.to_string_lossy().into_owned());
        let honest = &mut self.agentic_state.honest;
        if honest.questions.len() >= MOST_QUESTIONS {
            honest.questions.remove(0);
        }
        honest.next_question += 1;
        honest.revision += 1;
        honest.questions.push(PendingQuestion {
            id: honest.next_question,
            chat,
            path,
            line,
            question,
            answer: None,
            hidden: false,
        });
        self.agentic_state.dirty = true;
        self.set_status(format!("An agent asks about {name}:{line}"), false);
        true
    }

    /// Puts a note of an agent beside a line. It stays until somebody closes it.
    pub(super) fn agentic_note(&mut self, chat: Option<u64>, path: PathBuf, line: usize, text: String) {
        let honest = &mut self.agentic_state.honest;
        // A line has one note, and what is said later is what counts.
        honest.notes.retain(|note| note.line != line || !same_debug_source(&note.path, &path));
        if honest.notes.len() >= MOST_QUESTIONS {
            honest.notes.remove(0);
        }
        honest.next_question += 1;
        honest.revision += 1;
        honest.notes.push(MarginNote { id: honest.next_question, chat, path, line, text });
        self.agentic_state.dirty = true;
    }

    fn agentic_answer(&mut self, id: u64, answer: String) {
        let honest = &mut self.agentic_state.honest;
        let Some(question) = honest.questions.iter_mut().find(|q| q.id == id) else {
            return;
        };
        question.answer = Some(answer);
        question.hidden = true;
        let chat = question.chat;
        honest.revision += 1;
        if self.agentic_state.turns.contains_key(&chat) {
            self.set_status("The answer is sent when the agent is done", false);
        } else {
            self.agentic_send_answers(chat);
        }
    }

    /// Sends the answers given to the questions of `chat`, once its agent is free.
    fn agentic_send_answers(&mut self, chat: u64) {
        if self.agentic_state.turns.contains_key(&chat)
            || self.agentic_state.fleet.chat(chat).is_none()
        {
            return;
        }
        let mut text = String::new();
        for question in &self.agentic_state.honest.questions {
            if question.chat != chat {
                continue;
            }
            if let Some(answer) = &question.answer {
                let _ = writeln!(
                    text,
                    "Answer to your question at {}:{} (\"{}\"): {answer}",
                    question.path.display(),
                    question.line,
                    question.question
                );
            }
        }
        if text.is_empty() {
            return;
        }
        self.agentic_send_to(chat, text.trim_end().to_owned());
        // a send that didn't start keeps the answers for another try
        if self.agentic_state.turns.contains_key(&chat) {
            let honest = &mut self.agentic_state.honest;
            honest
                .questions
                .retain(|q| q.chat != chat || q.answer.is_none());
            honest.revision += 1;
        }
    }

    /// Shows the questions and notes about the open file in its margin.
    fn agentic_sync_hints(&mut self) {
        let honest = &mut self.agentic_state.honest;
        if honest.questions.is_empty() && honest.notes.is_empty() && honest.hinted.is_none() {
            return;
        }
        {
            let mut closed = honest.closed_hints.borrow_mut();
            for closed in closed.drain(..) {
                if let Some(question) = honest.questions.iter_mut().find(|q| {
                    closed.strip_prefix("ask:").and_then(|n| n.parse().ok()) == Some(q.id)
                }) {
                    question.hidden = true;
                    honest.revision += 1;
                }
                if let Some(id) = closed.strip_prefix("note:").and_then(|id| id.parse::<u64>().ok()) {
                    honest.notes.retain(|note| note.id != id);
                    honest.revision += 1;
                }
            }
        }
        let Some(tab) = self.editor.active_tab().map(|tab| tab.id()) else {
            return;
        };
        let Some((version, shown)) = self.with_mounted_editor(|editor| {
            (editor.document().version(), editor.agent_hints().len())
        }) else {
            return;
        };
        let revision = self.agentic_state.honest.revision;
        let now = Hinted {
            tab,
            version,
            revision,
            count: shown,
        };
        if self.agentic_state.honest.hinted == Some(now) {
            return;
        }
        let Some(path) = self.editor.active_tab().and_then(|tab| tab.path()) else {
            return;
        };
        let hints: Vec<AgentHint> = self
            .agentic_state
            .honest
            .questions
            .iter()
            .filter(|q| !q.hidden && same_debug_source(&q.path, path))
            .map(|q| AgentHint {
                id: format!("ask:{}", q.id),
                line: q.line.saturating_sub(1),
                // past the end: the note sits after the line's text
                column: usize::MAX,
                text: format!("{} (answer in Agents)", q.question),
            })
            .chain(
                self.agentic_state
                    .honest
                    .notes
                    .iter()
                    .filter(|note| same_debug_source(&note.path, path))
                    .map(|note| AgentHint {
                        id: format!("note:{}", note.id),
                        line: note.line.saturating_sub(1),
                        column: usize::MAX,
                        text: note.text.clone(),
                    }),
            )
            .collect();
        let count = hints.len();
        let closed = Rc::clone(&self.agentic_state.honest.closed_hints);
        self.with_mounted_editor(|editor| {
            editor.on_agent_hint_dismissed = Some(Box::new(move |id| {
                closed.borrow_mut().push(id.to_owned());
            }));
            editor.set_agent_hints(hints);
        });
        let honest = &mut self.agentic_state.honest;
        honest.hinted = (!honest.questions.is_empty() || !honest.notes.is_empty()).then_some(Hinted { count, ..now });
        self.ui.request_redraw();
    }

    /// The turns and questions the view lists. `true` when it was given something new.
    fn agentic_push_honesty(&mut self) -> bool {
        let Some(widget) = self.agentic_state.widget else {
            return false;
        };
        let selected = self.agentic_state.fleet.selected;
        let honest = &mut self.agentic_state.honest;
        let mut turns = honest.looks_for_turns.take();
        if honest.shown_turns != selected {
            // Until they are found there are none, because the ones from before may be gone.
            turns = Some(Vec::new());
            honest.looks_for_turns.stop();
            if let Some((chat, store)) = selected.zip(undo_store()) {
                let started = takes_back::Started::of(&self.agentic_state.fleet);
                turns = honest.looks_for_turns.begin("agent-turns", self.tools.debug.waker(), move || started.turns_back(&store, chat)).or(turns);
            }
        }
        let questions_stale = honest.shown_revision != honest.revision;
        if turns.is_none() && !questions_stale {
            return false;
        }
        let questions = questions_stale.then(|| {
            honest
                .questions
                .iter()
                .filter(|q| q.answer.is_none())
                .map(|q| QuestionRow {
                    id: q.id,
                    name: q
                        .path
                        .file_name()
                        .map_or_else(String::new, |name| name.to_string_lossy().into_owned()),
                    line: q.line,
                    question: q.question.clone(),
                })
                .collect::<Vec<_>>()
        });
        let revision = honest.revision;
        let Some(view) = self.ui.get_mut::<AgenticView>(widget) else {
            return false;
        };
        if let Some(turns) = turns {
            view.set_turns(turns);
        }
        if let Some(questions) = questions {
            view.set_questions(questions);
        }
        self.agentic_state.honest.shown_turns = selected;
        self.agentic_state.honest.shown_revision = revision;
        true
    }

    /// A test task ran to its end: what a later claim about the tests is held against.
    pub(super) fn agentic_note_test_task(&mut self, started: SystemTime, exit_code: i32) {
        self.agentic_state.honest.task_run = Some(RunReceipt {
            started,
            passed: None,
            failed: usize::from(exit_code != 0),
        });
    }

    /// Holds an answer that says the tests pass against the last run Hex saw.
    fn agentic_check_claim(&mut self, id: u64) {
        let claims = self.agentic_state.fleet.chat(id).is_some_and(|chat| {
            chat.messages
                .iter()
                .rev()
                .take_while(|m| m.role != Role::User)
                .find(|m| m.role == Role::Agent)
                .is_some_and(|m| receipts::claims_passing_tests(&m.text))
        });
        if !claims {
            return;
        }
        let state = &self.agentic_state;
        let families = state.fleet.families();
        let Some(whole) = families.whole(id) else { return };
        let since = whole.chat.messages.iter().rposition(|message| message.role == Role::User).unwrap_or(0);
        let rows = whole.chat.messages[since..].iter().filter(|message| message.role == Role::Tool).map(|message| message.text.as_str());
        let by_itself = receipts::ran_by_itself(rows).map(str::to_owned);
        let number = state.honest.numbers.get(&id).copied();
        // Whoever only explains a test has nothing to prove.
        let has_changed = whole.changes.iter().any(|(keeper, change)| *keeper != id || change.turn.is_none() || change.turn == number);
        if !has_changed && by_itself.is_none() {
            return;
        }
        let run = [
            self.testing_last_receipt(),
            self.agentic_state.honest.task_run,
        ]
        .into_iter()
        .flatten()
        .max_by_key(|run| run.started);
        let Some((run, root)) = run.zip(self.primary_root()) else {
            self.agentic_stamp(id, receipts::stamp(None, false, by_itself.as_deref()));
            return;
        };
        let (send, stale) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            // the chat may be closed by then
            let _ = send.send(receipts::written_since(&root, run.started));
        });
        self.agentic_state.honest.checks.push((id, run, stale, by_itself));
    }

    /// `true` while a claim is still being checked.
    fn agentic_poll_claims(&mut self) -> bool {
        let mut at = 0;
        while at < self.agentic_state.honest.checks.len() {
            let (id, run, stale, by_itself) = &self.agentic_state.honest.checks[at];
            let (id, run, by_itself) = (*id, *run, by_itself.clone());
            match stale.try_recv() {
                Ok(stale) => {
                    self.agentic_state.honest.checks.remove(at);
                    self.agentic_stamp(id, receipts::stamp(Some(run), stale, by_itself.as_deref()));
                    self.agentic_save_chats();
                }
                Err(TryRecvError::Disconnected) => {
                    self.agentic_state.honest.checks.remove(at);
                }
                Err(TryRecvError::Empty) => at += 1,
            }
        }
        !self.agentic_state.honest.checks.is_empty()
    }

    fn agentic_stamp(&mut self, id: u64, text: String) {
        let now = clock_ms();
        if let Some(chat) = self.agentic_state.fleet.chat_mut(id) {
            chat.messages.push(Message::new(Role::Notice, text, now));
            self.agentic_state.dirty = true;
        }
    }

    /// Duplicate a transcript, or retry a turn in a new chat with its prior context.
    fn agentic_fork_chat(&mut self, source: u64, retry_from: Option<usize>) {
        let Some(original) = self.agentic_state.fleet.chat(source) else {
            return;
        };
        let (messages, prompt) = if let Some(index) = retry_from {
            let Some((turn, message)) = original.messages.get(..=index).and_then(|history| {
                history
                    .iter()
                    .enumerate()
                    .rev()
                    .find(|(_, m)| m.role == Role::User)
            }) else {
                return;
            };
            (
                original.messages[..turn].to_vec(),
                Some(message.text.clone()),
            )
        } else {
            (original.messages.clone(), None)
        };
        let title = if original.title.is_empty() {
            "New chat"
        } else {
            &original.title
        };
        let name = match (&prompt, original.is_helper()) {
            (Some(_), _) => format!("{title} (retry)"),
            // It stands among the chats now, and the agent stays below its own.
            (None, true) => title.to_owned(),
            (None, false) => format!("{title} (copy)"),
        };
        let (provider, model, mode) = (original.provider, original.model.clone(), original.mode);
        let id = self.agentic_state.fleet.new_chat(provider, clock_ms());
        if let Some(chat) = self.agentic_state.fleet.chat_mut(id) {
            chat.title = name;
            chat.model = model;
            chat.mode = mode;
            chat.parent = Some(source);
            chat.messages = messages;
        }
        if let Some(prompt) = prompt {
            self.agentic_send(prompt);
        }
        self.agentic_save_chats();
    }

    fn agentic_copy_transcript(&mut self, id: u64) {
        let Some(chat) = self.agentic_state.fleet.chat(id) else {
            return;
        };
        if chat.messages.is_empty() {
            return;
        }
        let title = if chat.title.is_empty() {
            "New chat"
        } else {
            &chat.title
        };
        let mut markdown = format!("# {title}\n");
        for message in &chat.messages {
            let role = match message.role {
                Role::User => "You",
                Role::Agent => "Agent",
                Role::Tool => "Tool",
                Role::Notice => "Notice",
            };
            let _ = write!(markdown, "\n## {role}\n\n{}\n", message.text);
        }
        self.agentic_state.clipboard.push(markdown);
        self.set_status("Copied chat transcript", false);
    }

    fn agentic_model_options(&self, provider: ProviderKind) -> Vec<(String, String)> {
        if provider != ProviderKind::Local {
            return self.agentic_state.models.of(provider).into_iter().map(|model| (model.value, model.name)).collect();
        }
        let model = self.settings.borrow().local_ai_chat_model.clone();
        let name = if model.is_empty() { "Local model".to_owned() } else { model.clone() };
        vec![(model, name)]
    }

    /// The efforts that the model of the selected chat knows, the first one empty, and which of them is chosen. What was
    /// chosen for another model and isn't known here is left to the program.
    fn agentic_efforts(&self) -> (usize, Vec<String>) {
        let state = &self.agentic_state;
        let nobody = (state.default_provider.unwrap_or(ProviderKind::Local), "");
        let (provider, model) = state.fleet.selected_chat().map_or(nobody, |chat| (chat.provider, chat.model.as_str()));
        let mut words = vec![String::new()];
        words.extend(state.models.efforts(provider, model));
        let at = words.iter().position(|word| *word == state.effort).unwrap_or(0);
        (at, words)
    }

    /// What a program hears of the chosen effort. Nothing, when the model doesn't know it.
    fn agentic_effort(&self, provider: ProviderKind, model: &str) -> String {
        let state = &self.agentic_state;
        state.models.efforts(provider, model).into_iter().find(|word| *word == state.effort).unwrap_or_default()
    }

    fn agentic_models_file() -> Option<PathBuf> {
        super::session::rust_hex_data_dir().map(|folder| folder.join("agents").join("models.json"))
    }

    /// Re-sends the most recent user message of the selected chat.
    fn agentic_retry_last(&mut self) {
        let prompt = self
            .agentic_state
            .fleet
            .selected_chat()
            .and_then(|c| c.messages.iter().rev().find(|m| m.role == Role::User))
            .map(|m| m.text.clone());
        if let Some(prompt) = prompt {
            if let Some(id) = self.agentic_state.fleet.selected
                && let Some(chat) = self.agentic_state.fleet.chat_mut(id)
            {
                // Drop trailing error notices so retry doesn't pile up duplicates.
                while chat.messages.last().is_some_and(|m| m.error) {
                    chat.messages.pop();
                }
            }
            self.agentic_send(prompt);
        }
    }

    fn agentic_attach_active_file(&mut self) {
        let Some(path) = self.editor.active_path().map(std::path::Path::to_path_buf) else {
            self.set_status("No file is open to attach", true);
            return;
        };
        let name = self
            .primary_root()
            .and_then(|root| {
                path.strip_prefix(&root)
                    .ok()
                    .map(|p| p.to_string_lossy().replace('\\', "/"))
            })
            .unwrap_or_else(|| path.to_string_lossy().into_owned());
        if let Some(id) = self.agentic_state.widget
            && let Some(view) = self.ui.get_mut::<AgenticView>(id)
        {
            let mut text = view.composer_text().to_owned();
            if !text.is_empty() && !text.ends_with(' ') {
                text.push(' ');
            }
            text.push_str(&mentions::file(&name));
            text.push(' ');
            view.set_composer_text(&text);
        }
    }

    fn agentic_say_in_composer(&mut self, text: &str) {
        self.agentic_with_view(|view| view.set_composer_text(text));
    }

    /// Keeps `text` until the turn of the selected chat is over.
    fn agentic_send_later(&mut self, text: String) {
        let fleet = &self.agentic_state.fleet;
        let at_work = fleet.selected.filter(|id| self.agentic_state.turns.contains_key(id) && !fleet.chat(*id).is_some_and(Chat::is_inside));
        match at_work.and_then(|id| self.agentic_state.fleet.chat_mut(id)) {
            Some(chat) => {
                chat.queued.push(text);
                self.agentic_save_chats();
            }
            None => self.agentic_send(text),
        }
    }

    /// Gives back what waits, to be written on. What is there already stays behind it.
    fn agentic_take_from_queue(&mut self, at: usize) {
        let Some(chat) = self.agentic_state.fleet.selected.and_then(|id| self.agentic_state.fleet.chat_mut(id)) else { return };
        if at >= chat.queued.len() {
            return;
        }
        if let Some(many) = self.agentic_state.after_stop.get_mut(&chat.id).filter(|many| at < **many) {
            *many -= 1;
        }
        let mut text = chat.queued.remove(at);
        self.agentic_with_view(|view| {
            if !view.composer_text().trim().is_empty() {
                text = format!("{text}\n{}", view.composer_text());
            }
            view.set_composer_text(&text);
        });
        self.agentic_save_chats();
    }

    /// Sends the next message that waited for the end of the turn. After one that failed or was stopped it still waits,
    /// because it may not fit any more.
    fn agentic_send_queued(&mut self, id: u64) {
        if self.agentic_state.turns.contains_key(&id) {
            return;
        }
        // What was written after the stop was meant for afterwards.
        if let Some(many) = self.agentic_state.after_stop.remove(&id)
            && let Some(chat) = self.agentic_state.fleet.chat_mut(id)
        {
            let mut texts: VecDeque<String> = chat.queued.drain(..many.min(chat.queued.len())).collect();
            while let Some(text) = texts.pop_front() {
                self.agentic_send_to(id, text.clone());
                if !self.agentic_state.turns.contains_key(&id) {
                    texts.push_front(text);
                    break;
                }
            }
            if let Some(chat) = self.agentic_state.fleet.chat_mut(id) {
                chat.queued.splice(0..0, texts);
            }
            return;
        }
        let ended_well = |chat: &&mut Chat| chat.state == ChatState::Done && !chat.queued.is_empty();
        let Some(text) = self.agentic_state.fleet.chat_mut(id).filter(ended_well).map(|chat| chat.queued.remove(0)) else { return };
        self.agentic_send_to(id, text.clone());
        if !self.agentic_state.turns.contains_key(&id)
            && let Some(chat) = self.agentic_state.fleet.chat_mut(id)
        {
            chat.queued.insert(0, text);
        }
    }

    /// Shows the agents and sends `text` to the selected chat, for a button elsewhere in Hex
    /// such as a failed command's *Ask Agent*.
    pub(super) fn agentic_ask(&mut self, text: String) {
        self.agentic_set_active(true);
        if self.agentic_state.active {
            self.agentic_send(text);
        }
    }

    /// Sends `text` as the next turn of the selected chat (a new chat when none is selected).
    fn agentic_send(&mut self, text: String) {
        if self.agentic_state.fleet.selected_chat().is_none() {
            self.agentic_new_chat();
        }
        if let Some(id) = self.agentic_state.fleet.selected {
            self.agentic_send_to(id, text);
        }
    }

    /// The same for the chat `id`, whichever is in front.
    fn agentic_send_to(&mut self, id: u64, text: String) {
        // Agents were switched off meanwhile. What waits in a chat goes on waiting there.
        if !self.module_enabled(ModuleId::Agentic) {
            return;
        }
        if let Some(agent) = self.agentic_state.fleet.chat(id).filter(|chat| chat.is_inside()) {
            // Its program hears only its chat, which hands it on.
            let text = format!("For your agent \u{201c}{}\u{201d}: {text}", agent.title);
            let chat = self.agentic_state.fleet.program_of(id);
            if self.agentic_state.fleet.selected == Some(id) {
                self.agentic_select(chat);
            }
            return self.agentic_send_to(chat, text);
        }
        if self.agentic_state.turns.contains_key(&id) {
            self.agentic_say_meanwhile(id, text);
            return;
        }
        if let Some(chat) = self.agentic_state.fleet.chat_mut(id).filter(|chat| chat.lacks.is_some()) {
            // It hears that after its task, as soon as it begins.
            chat.messages.push(Message::new(Role::User, text, clock_ms()));
            self.agentic_state.dirty = true;
            return;
        }
        self.agentic_wait_for_providers();
        let now = clock_ms();
        let local = self.agentic_local_setup();
        let folder = self.primary_root().unwrap_or_else(|| PathBuf::from("."));
        let providers = self.agentic_state.providers.clone();
        let Some(chat) = self.agentic_state.fleet.chat_mut(id) else {
            return;
        };
        let provider = chat.provider;
        let info = providers.into_iter().find(|p| p.kind == provider);
        // a program that is not there is said at once, not as a failed run
        if provider != ProviderKind::Local
            && let Some(ProviderStatus::Missing(why)) = info.as_ref().map(|p| p.status.clone())
        {
            let mut note = Message::new(Role::Notice, why, now);
            note.error = true;
            let why = note.text.clone();
            chat.messages.push(note);
            self.agentic_state.dirty = true;
            if let Some((maker, _)) = provider.maker() {
                let page = AppAction::RunCommand(format!("{MAKER}{}", provider.id()));
                self.shell_ask(NoticeSeverity::Warning, why, vec![NoticeAction::new(format!("Open the Page of {maker}"), page)], None);
            }
            return;
        }
        // the local model that isn't where the settings say it is, said before a turn is started
        if provider == ProviderKind::Local
            && let LocalCheck::Broken(why) = providers::check_local(&local)
        {
            let mut note = Message::new(Role::Notice, why.clone(), now);
            note.error = true;
            chat.messages.push(note);
            chat.state = ChatState::Failed;
            self.agentic_state.dirty = true;
            self.set_status(why, true);
            return;
        }
        // An agent runs the hooks and the servers that a project names, and in this way it asks nobody. The model on
        // this computer starts nothing.
        let again = text.clone();
        let goes_on = move |app: &mut Self| {
            if app.agentic_state.fleet.selected == Some(id) && app.module_enabled(ModuleId::Agentic) {
                app.agentic_say_in_composer("");
            }
            app.agentic_send_to(id, again);
        };
        if provider != ProviderKind::Local && !self.tools_may_run("The agent", &folder, goes_on) {
            if self.agentic_state.fleet.selected == Some(id) {
                self.agentic_say_in_composer(&text);
            }
            return;
        }
        let Some(chat) = self.agentic_state.fleet.chat_mut(id) else {
            return;
        };
        let next = chat.next_turn(&text);
        if chat.title.is_empty() {
            chat.title = title_from(&text);
        }
        let (mode, asked) = (chat.mode, text.clone());
        chat.messages.push(Message::new(Role::User, text, now));
        chat.state = ChatState::Working;
        chat.turn_began_ms = Some(now);
        let model = chat.model.clone();
        let effort = self.agentic_effort(provider, &model);
        // The project is read before the program hears anything.
        let before = self.agentic_follow_turn(id, &folder, &asked);
        self.agentic_state.ahead.remove(&id);
        let request = TurnRequest {
            provider,
            program: info.and_then(|p| p.program),
            prompt: next.prompt,
            anew: next.anew,
            folder,
            model,
            mode,
            session: next.session,
            tools: None,
            history: next.history,
            local,
            effort,
            before: Some(before),
            temp: None,
        };
        self.agentic_start_turn(id, request);
        self.agentic_state.dirty = true;
        self.agentic_save_chats();
    }

    /// The provider of the selected chat, or of the next one.
    fn agentic_provider(&self) -> ProviderKind {
        let state = &self.agentic_state;
        state.fleet.selected_chat().map_or(state.default_provider.unwrap_or(ProviderKind::Local), |chat| chat.provider)
    }

    /// What keeps the agent of the selected chat from an answer. A turn that failed says it in the chat itself.
    fn agentic_trouble(&self) -> Option<String> {
        let kind = self.agentic_provider();
        let status = self.agentic_state.providers.iter().find(|provider| provider.kind == kind).map(|provider| &provider.status);
        match status {
            Some(ProviderStatus::Missing(why)) => Some(why.clone()),
            _ if kind == ProviderKind::Local => self.agentic_state.local.trouble(),
            _ => None,
        }
    }

    /// On quit: persists chats, stops every turn, the local llama-server Hex started, and the way to the tools.
    pub(super) fn agentic_shutdown(&mut self) {
        let now = clock_ms();
        self.agentic_state.fleet.chats.iter_mut().for_each(|chat| chat.turn_ends(now));
        self.agentic_forget_removed();
        self.agentic_forget_all_temps();
        self.agentic_save_chats();
        // Dropping a turn stops it, and dropping a program ends it.
        let mut programs = std::mem::take(&mut self.agentic_state.programs);
        let mut ends: HashMap<u64, Box<dyn FnOnce() + Send>> = HashMap::new();
        for (id, turn) in self.agentic_state.turns.drain() {
            let program = programs.remove(&id);
            ends.insert(id, Box::new(move || drop((turn, program))));
        }
        for (id, program) in programs {
            ends.insert(id, Box::new(move || drop(program)));
        }
        // What running turns had changed can still be taken back next time.
        self.agentic_settle_all(ends);
        let file = self.agentic_state.file.clone();
        self.farewell.run("hex-close-chats", move || file.finish(Duration::from_secs(20)));
        self.farewell.run("hex-close-llama", driver::shutdown_local);
        self.agent_tools_close();
    }
}

/// Opens a folder in the system's file manager.
fn open_in_shell(path: &std::path::Path) -> std::io::Result<()> {
    let program = if cfg!(windows) {
        "explorer"
    } else if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    std::process::Command::new(program)
        .arg(path)
        .spawn()
        .map(|_| ())
}

impl super::HexApp {
    /// Directory where agent chat transcripts live (`<data_dir>/agents/chats`).
    pub(super) fn agentic_data_chats_dir() -> Option<PathBuf> {
        super::session::rust_hex_data_dir().map(|d| d.join("agents").join("chats"))
    }

    fn agentic_chats_file() -> Option<PathBuf> {
        Self::agentic_data_chats_dir().map(|d| d.join("chats.json"))
    }

    /// The chats as they are now, for the file at `path`.
    fn agentic_chats_job(&self, path: &Path) -> chats_file::Job {
        let fleet = &self.agentic_state.fleet;
        chats_file::Job { path: path.to_path_buf(), chats: fleet.chats.clone(), selected: fleet.selected }
    }

    /// Writes the chats, on a thread of their own.
    fn agentic_save_chats(&mut self) {
        (self.agentic_state.unsaved, self.agentic_state.saved_ms) = (false, clock_ms());
        if let Some(path) = Self::agentic_chats_file() {
            self.agentic_state.file.keep(self.agentic_chats_job(&path));
        }
    }

    /// Once a frame: while an agent works the chats are written every few seconds.
    fn agentic_save_meanwhile(&mut self, c: &mut SceneContext<'_>) {
        if let Some(why) = self.agentic_state.file.trouble() {
            self.log_output(why);
        }
        if !self.agentic_state.unsaved {
            return;
        }
        let since = clock_ms().saturating_sub(self.agentic_state.saved_ms);
        if since >= SAVE_MS {
            self.agentic_save_chats();
        } else {
            c.commands.request_redraw_after(Duration::from_millis(SAVE_MS - since));
        }
    }

    #[cfg(test)]
    fn agentic_save_chats_in(&mut self, path: &Path) {
        self.agentic_state.file.save(&self.agentic_chats_job(path));
        if let Some(why) = self.agentic_state.file.trouble() {
            self.log_output(why);
        }
    }

    fn agentic_load_chats(&mut self, path: &Path) {
        if let Some((chats, selected)) = chats_file::ChatsFile::load(path) {
            self.agentic_state.fleet.restore(chats, selected);
            self.agentic_state.file.has_read(&self.agentic_state.fleet.chats);
            self.agentic_state.dirty = true;
        }
    }

    fn agentic_limits_path() -> Option<PathBuf> {
        super::session::rust_hex_data_dir().map(|d| d.join("agents").join("limits.tsv"))
    }

    fn agentic_ensure_limits_loaded(&mut self) {
        if self.agentic_state.limits_loaded {
            return;
        }
        self.agentic_state.limits_loaded = true;
        if let Some(path) = Self::agentic_chats_file() {
            self.agentic_load_chats(&path);
        }
        if let Some(file) = Self::agentic_models_file() {
            self.agentic_state.models = Known::read(&file);
        }
        let Some(path) = Self::agentic_limits_path() else {
            return;
        };
        let Ok(text) = std::fs::read_to_string(path) else {
            return;
        };
        for line in text.lines() {
            let mut cols = line.split('\t');
            let Some(key) = cols.next() else { continue };
            if key == "harness" {
                if let Some(calls) = cols.next().and_then(|s| s.parse::<usize>().ok()) {
                    self.agentic_state.harness_calls = calls;
                }
            }
        }
    }

    fn agentic_save_limits(&self) {
        let Some(path) = Self::agentic_limits_path() else {
            return;
        };
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let out = format!("harness\t{}\n", self.agentic_state.harness_calls);
        let _ = std::fs::write(path, out);
    }
}

/// The size of the files under a folder, to a depth that a loop of links can't pass.
fn folder_size(dir: &std::path::Path, depth: usize) -> u64 {
    if depth > 12 {
        return 0;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    entries
        .flatten()
        .map(|entry| match entry.file_type() {
            Ok(t) if t.is_dir() => folder_size(&entry.path(), depth + 1),
            Ok(t) if t.is_file() => entry.metadata().map_or(0, |m| m.len()),
            _ => 0,
        })
        .sum()
}

/// What the view shows of a message: all of it, or the beginning and the end of one that is far too long.
fn shown(text: &str) -> String {
    if text.len() <= MOST_SHOWN {
        return text.to_owned();
    }
    let half = MOST_SHOWN / 2;
    let head = &text[..text.floor_char_boundary(half)];
    let head = &head[..head.rfind('\n').filter(|at| *at > half / 2).unwrap_or(head.len())];
    let tail = &text[text.ceil_char_boundary(text.len() - half)..];
    let tail = &tail[tail.find('\n').filter(|at| *at < half / 2).map_or(0, |at| at + 1)..];
    // Code that is cut in the middle stays code on both sides.
    let is_in_code = |before: &str| before.lines().filter(|line| line.trim_start().starts_with("```")).count() % 2 == 1;
    let ends = if is_in_code(head) { "\n```" } else { "" };
    let begins = if is_in_code(&text[..text.len() - tail.len()]) { "```\n" } else { "" };
    let out = human_size((text.len() - head.len() - tail.len()) as u64);
    format!("{head}{ends}\n\n*{out} are left out here. Copy Transcript as Markdown has all of it.*\n\n{begins}{tail}")
}

fn human_size(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["B", "KB", "MB", "GB"];
    let mut size = bytes as f64;
    let mut unit = 0;
    while size >= 1024.0 && unit + 1 < UNITS.len() {
        size /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{size:.1} {}", UNITS[unit])
    }
}

/// Where a file an agent named is: agents run in the first folder of the workspace.
fn agent_path(root: Option<&Path>, path: &str) -> PathBuf {
    let path = PathBuf::from(path);
    match root {
        Some(root) if path.is_relative() => root.join(path),
        _ => path,
    }
}

fn undo_store() -> Option<UndoStore> {
    super::session::rust_hex_data_dir().map(|dir| UndoStore::new(&dir))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::HexApp;
    use crate::app::args::LaunchOptions;
    use crate::app::shortcut_tests::{app, with_a_file};
    use horizon_core::Rect;

    fn edit(old: &str, new: &str) -> (String, String) {
        (old.to_owned(), new.to_owned())
    }

    #[test]
    fn welcome_comes_back_after_a_mode_covered_the_workbench() {
        let mut app = HexApp::new(LaunchOptions::default());
        app.welcome.mount(&mut app.ui, None, &app.theme);
        let root = app.welcome.root().expect("mounted");
        let body = Rect::new(0.0, 0.0, 1200.0, 800.0);
        for covered in [false, true, false, true, false] {
            app.agentic_state.active = covered;
            app.chrome_layout_welcome(body);
            assert_eq!(app.ui.is_visible(root), !covered);
        }
    }

    #[test]
    fn rejected_edits_are_undone_newest_first_keeping_line_endings() {
        let edits = [edit("one", "two"), edit("two\nend", "three\nend")];
        assert_eq!(
            revert_edits("a\r\nthree\r\nend\r\n", &edits).as_deref(),
            Some("a\r\none\r\nend\r\n")
        );
    }

    #[test]
    fn a_reject_that_is_not_certain_changes_nothing() {
        // Edited since, there twice, never applied, and nothing recorded to put back.
        assert_eq!(revert_edits("mine", &[edit("one", "two")]), None);
        assert_eq!(revert_edits("two two", &[edit("one", "two")]), None);
        assert_eq!(revert_edits("a\nb", &[edit("a\nb", "a")]), None);
        assert_eq!(revert_edits("whole file", &[edit("", "whole file")]), None);
    }

    /// A folder of its own for a file of chats.
    fn chats_file(name: &str) -> (PathBuf, PathBuf) {
        let folder = std::env::temp_dir().join(format!("hex-chats-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).expect("a folder");
        let file = folder.join("chats.json");
        (folder, file)
    }

    fn hex_with_chats(file: &std::path::Path) -> HexApp {
        let mut app = HexApp::new(LaunchOptions::default());
        app.agentic_load_chats(file);
        app
    }

    fn say(app: &mut HexApp, chat: u64, text: &str) {
        let chat = app.agentic_state.fleet.chat_mut(chat).expect("the chat");
        chat.messages.push(Message::new(Role::User, text, 1));
    }

    fn said(app: &HexApp) -> Vec<(u64, Vec<&str>)> {
        let mut chats: Vec<_> =
            app.agentic_state.fleet.chats.iter().map(|chat| (chat.id, chat.messages.iter().map(|m| m.text.as_str()).collect())).collect();
        chats.sort();
        chats
    }

    #[test]
    fn two_hex_keep_the_chats_of_each_other() {
        let (folder, file) = chats_file("two");
        let new = |app: &mut HexApp| app.agentic_state.fleet.new_chat(ProviderKind::ClaudeCode, 1);
        let mut first = hex_with_chats(&file);
        let (common, gone) = (new(&mut first), new(&mut first));
        first.agentic_save_chats_in(&file);
        let mut second = hex_with_chats(&file);
        assert_eq!(second.agentic_state.fleet.chats.len(), 2);

        say(&mut first, common, "from the first");
        let of_first = new(&mut first);
        say(&mut first, of_first, "one");
        first.agentic_save_chats_in(&file);
        second.agentic_state.fleet.chats.retain(|chat| chat.id != gone);
        // Of another process it has another number anyway.
        let of_second = new(&mut second).max(of_first + 1);
        second.agentic_state.fleet.chats.last_mut().expect("the new one").id = of_second;
        say(&mut second, of_second, "two");
        second.agentic_save_chats_in(&file);
        first.agentic_save_chats_in(&file);

        let third = hex_with_chats(&file);
        assert_eq!(said(&third), [(common, vec!["from the first"]), (of_first, vec!["one"]), (of_second, vec!["two"])]);
        std::fs::remove_dir_all(folder).expect("removed");
    }

    #[test]
    fn a_file_of_chats_that_cannot_be_read_is_put_aside() {
        let (folder, file) = chats_file("broken");
        let mut app = hex_with_chats(&file);
        app.agentic_state.fleet.new_chat(ProviderKind::ClaudeCode, 1);
        app.agentic_save_chats_in(&file);
        for broken in ["{\"chats\": [{\"id\": 1, ", "[]"] {
            std::fs::write(&file, broken).expect("written");
            assert!(hex_with_chats(&file).agentic_state.fleet.chats.is_empty());
            // What didn't change since the last save is written again too.
            app.agentic_state.fleet.new_chat(ProviderKind::ClaudeCode, 1);
            app.agentic_save_chats_in(&file);
            assert_eq!(said(&hex_with_chats(&file)), said(&app));
            let files = std::fs::read_dir(&folder).expect("the folder").filter_map(|entry| std::fs::read_to_string(entry.ok()?.path()).ok());
            assert_eq!(files.filter(|text| text == broken).count(), 1);
        }
        std::fs::remove_file(&file).expect("removed");
        app.agentic_save_chats_in(&file);
        assert_eq!(said(&hex_with_chats(&file)), said(&app));
        std::fs::remove_dir_all(folder).expect("removed");
    }

    #[test]
    fn an_effort_is_only_sent_to_a_model_that_knows_it() {
        let mut app = HexApp::new(LaunchOptions::default());
        let kind = ProviderKind::Codex;
        let model = |value: &str, efforts: &[&str]| Model {
            value: value.to_owned(),
            name: value.to_uppercase(),
            efforts: efforts.iter().map(|word| (*word).to_owned()).collect(),
        };
        app.agentic_state.models.learn(kind, vec![model("", &["low"]), model("a", &["low", "max"]), model("b", &["low"])], None);
        let chat = app.agentic_state.fleet.new_chat(kind, 1);
        app.agentic_state.fleet.selected = Some(chat);
        app.agentic_state.fleet.chat_mut(chat).expect("the chat").model = "a".to_owned();
        app.agentic_state.effort = "max".to_owned();
        assert_eq!(app.agentic_efforts(), (2, vec![String::new(), "low".to_owned(), "max".to_owned()]));
        assert_eq!((app.agentic_effort(kind, "a").as_str(), app.agentic_effort(kind, "b").as_str()), ("max", ""));
        app.agentic_state.fleet.chat_mut(chat).expect("the chat").model = "b".to_owned();
        assert_eq!(app.agentic_efforts().0, 0, "the pill says what is sent");
        let named = app.agentic_model_options(kind);
        assert_eq!(named[1], ("a".to_owned(), "A".to_owned()));
    }

    #[test]
    fn an_agent_waits_until_the_folder_is_trusted_and_the_text_stays() {
        let (mut window, folder) = with_a_file("trust-agent");
        let hex = app(&mut window);
        let kind = ProviderKind::ClaudeCode;
        // The programs of this computer aren't asked for their versions, which on a busy one takes longer than the test.
        hex.agentic_state.looked = true;
        hex.agentic_set_active(true);
        hex.agentic_state.providers = vec![ProviderInfo { status: ProviderStatus::Ready, ..ProviderInfo::checking(kind) }];
        let chat = hex.agentic_state.fleet.new_chat(kind, 1);
        hex.agentic_state.fleet.selected = Some(chat);
        hex.agentic_send("Change it".to_owned());
        let messages = |hex: &HexApp| {
            let chat = hex.agentic_state.fleet.chats.iter().find(|it| it.id == chat).expect("the chat");
            chat.messages.iter().map(|message| message.text.clone()).collect::<Vec<_>>()
        };
        assert!(hex.tools_state.after_trust.is_some());
        assert!(hex.agentic_state.turns.is_empty() && messages(hex).is_empty());
        let view = hex.agentic_state.widget.and_then(|id| hex.ui.get_mut::<AgenticView>(id)).expect("the view");
        assert_eq!(view.composer_text(), "Change it");

        // It goes on after the yes. The agent isn't there any more, so none starts here.
        hex.agentic_state.providers[0].status = ProviderStatus::Missing("Not installed".to_owned());
        assert!(hex.tools_handle_command("debug.trust_workspace_and_run"));
        assert!(hex.tools.policy.trusts(&folder.join("project")));
        assert_eq!(messages(hex), ["Not installed"]);
        drop(window);
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn a_question_stands_in_its_chat_and_on_a_card_only_while_another_is_in_front() {
        let mut app = HexApp::new(LaunchOptions::default());
        app.agentic_state.looked = true;
        let kind = ProviderKind::Codex;
        let (chat, other) = (app.agentic_state.fleet.new_chat(kind, 1), app.agentic_state.fleet.new_chat(kind, 1));
        app.agentic_set_active(true);
        app.agentic_select(chat);
        app.agentic_state.fleet.chat_mut(chat).expect("the chat").state = ChatState::Working;
        let push = |number| Question { number, says: "wants to run `git push`. It says: You asked for it".to_owned(), about: About::Command("git push".to_owned()) };
        app.agent_tools_ask_for(chat, chat, push(1));
        app.agent_tools_ask_for(chat, chat, push(2));
        let asks = app.agent_tools_asks(chat);
        assert_eq!((asks.len(), app.agent_tools_asks(other).len()), (2, 0));
        assert_eq!([&asks[0].asks, &asks[0].code, &asks[0].about], ["May it run this command?", "git push", "It says: You asked for it"]);
        let labels: Vec<&str> = asks[0].answers.iter().map(|(label, _)| label.as_str()).collect();
        assert_eq!((labels, asks[0].has_no), (vec!["Run It Once", "No"], true));
        assert!(app.shell_open_cards_test().is_empty(), "it stands in front of the person already");
        let row = rows::note(&app.agentic_state.fleet.families().whole(chat).expect("the chat"), app.agent_tools_wants(chat).as_deref());
        assert!(row.starts_with("wants to run git push"), "{row}");

        app.agentic_select(other);
        app.agent_tools_cards();
        assert_eq!(app.shell_open_cards_test(), [["Run It Once", "Show the Chat", "No"]; 2]);
        // They say the same, and the card of the other one stays.
        app.agent_tools_answer(asks[0].number, None);
        app.agent_tools_cards();
        assert_eq!(app.shell_open_cards_test().len(), 1);
        assert_eq!(app.agentic_state.fleet.chat(chat).expect("the chat").state, ChatState::Waiting);

        assert!(app.agentic_handle_command(&format!("{SHOW_QUESTION}{}", asks[1].number)));
        assert_eq!(app.agentic_state.fleet.selected, Some(chat));
        app.agentic_handle_event(AgenticEvent::Answer { question: asks[1].number, answer: 2 });
        assert!(app.agent_tools_asks(chat).is_empty());
        assert_eq!(app.agentic_state.fleet.chat(chat).expect("the chat").state, ChatState::Working);
    }

    #[test]
    fn what_waits_for_the_end_of_a_turn_is_never_lost() {
        let mut app = HexApp::new(LaunchOptions::default());
        let kind = ProviderKind::Codex;
        app.agentic_state.looked = true;
        app.agentic_state.providers = vec![ProviderInfo { status: ProviderStatus::Missing("Not installed".to_owned()), ..ProviderInfo::checking(kind) }];
        let id = app.agentic_state.fleet.new_chat(kind, 1);
        let queued = |app: &HexApp| app.agentic_state.fleet.chat(id).expect("the chat").queued.clone();
        app.agentic_state.fleet.chat_mut(id).expect("the chat").queued = vec!["First".to_owned(), "Then".to_owned()];
        for (state, said) in [(ChatState::Stopped, 0), (ChatState::Failed, 0), (ChatState::Done, 1)] {
            app.agentic_state.fleet.chat_mut(id).expect("the chat").state = state;
            app.agentic_send_queued(id);
            assert_eq!((queued(&app).len(), app.agentic_state.fleet.chat(id).expect("the chat").messages.len()), (2, said), "{state:?}");
        }
        app.agentic_set_active(true);
        app.agentic_say_in_composer("and this");
        app.agentic_handle_event(AgenticEvent::TakeBack(0));
        app.agentic_with_view(|view| assert_eq!(view.composer_text(), "First\nand this"));
        assert_eq!(queued(&app), ["Then"]);
    }

    #[test]
    fn all_changes_are_taken_back_and_what_cannot_be_stays_in_the_list() {
        let (mut window, folder) = with_a_file("reject-all");
        let hex = app(&mut window);
        let root = hex.primary_root().expect("a folder");
        let chat = hex.agentic_state.fleet.new_chat(ProviderKind::Codex, 1);
        for (name, there) in [("Gate.hor", "one\nnew\n"), ("Door.hor", "written by the person since\n")] {
            std::fs::write(root.join(name), there).expect("written");
            let change = FileChange { path: name.to_owned(), tool: "Edit".to_owned(), old: "old".to_owned(), new: "new".to_owned(), ..FileChange::default() };
            hex.agentic_state.fleet.chat_mut(chat).expect("the chat").changes.push(change);
        }
        hex.agentic_find_lines(chat);
        let lines = |hex: &HexApp| hex.agentic_state.fleet.chat(chat).expect("the chat").changes.iter().map(|change| (change.path.clone(), change.line)).collect::<Vec<_>>();
        assert_eq!(lines(hex), [("Gate.hor".to_owned(), Some(2)), ("Door.hor".to_owned(), None)]);
        hex.agentic_handle_event(AgenticEvent::RejectAll);
        assert_eq!(lines(hex), [("Door.hor".to_owned(), None)]);
        assert_eq!(std::fs::read_to_string(root.join("Gate.hor")).expect("the file"), "one\nold\n");
        assert_eq!(hex.status.message, "Took back the changes to 1 file. Door.hor stays, because it was changed after the agent. Source Control may have what was before.");
        hex.agentic_handle_event(AgenticEvent::AcceptAll);
        assert_eq!(hex.agentic_state.fleet.chat(chat).expect("the chat").accepted, [1, 1, 1]);
        drop(window);
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn another_agent_gets_a_chat_of_its_own_when_something_was_said() {
        let mut app = HexApp::new(LaunchOptions::default());
        let id = app.agentic_state.fleet.new_chat(ProviderKind::Codex, 1);
        app.agentic_handle_event(AgenticEvent::PickProvider(ProviderKind::ClaudeCode));
        assert_eq!((app.agentic_state.fleet.chats.len(), app.agentic_provider()), (1, ProviderKind::ClaudeCode));
        say(&mut app, id, "Hello");
        app.agentic_handle_event(AgenticEvent::PickProvider(ProviderKind::ClaudeCode));
        assert_eq!(app.agentic_state.fleet.chats.len(), 1);
        app.agentic_handle_event(AgenticEvent::PickProvider(ProviderKind::Codex));
        assert_eq!((app.agentic_state.fleet.chats.len(), app.agentic_provider()), (2, ProviderKind::Codex));
        assert_eq!(app.agentic_state.fleet.chat(id).expect("the chat").provider, ProviderKind::ClaudeCode);
    }

    #[test]
    fn a_copy_of_a_chat_knows_what_was_said() {
        let mut app = HexApp::new(LaunchOptions::default());
        let original = app.agentic_state.fleet.new_chat(ProviderKind::ClaudeCode, 1);
        say(&mut app, original, "Remember the word marzipan");
        let chat = app.agentic_state.fleet.chat_mut(original).expect("the chat");
        chat.messages.push(Message::new(Role::Agent, "I do.", 1));
        chat.session = Some("of the original".to_owned());

        app.agentic_fork_chat(original, None);
        let copy = app.agentic_state.fleet.selected.expect("the copy is shown");
        assert_ne!(copy, original);
        let next = app.agentic_state.fleet.chat_mut(copy).expect("the copy").next_turn("Which word?");
        assert_eq!(next.session, None, "the copy has a conversation of its own");
        assert!(next.prompt.contains("marzipan") && next.prompt.ends_with("Which word?"), "{}", next.prompt);
        let next = app.agentic_state.fleet.chat_mut(original).expect("the chat").next_turn("Which word?");
        assert_eq!((next.prompt.as_str(), next.session.as_deref()), ("Which word?", Some("of the original")));
    }

    #[test]
    fn of_a_very_long_answer_the_view_gets_both_ends() {
        assert_eq!(shown("short"), "short");
        let long = format!("begin\n```rs\n{}```\nthe end", "let ü = 1;\n".repeat(400_000));
        let seen = shown(&long);
        assert!(seen.len() < MOST_SHOWN + 200 && seen.starts_with("begin\n```rs\n") && seen.ends_with("```\nthe end"));
        assert!(seen.contains("\n```\n\n*4.5 MB are left out here."), "the code before it ends: {}", &seen[MOST_SHOWN / 2 - 40..MOST_SHOWN / 2 + 160]);
        assert_eq!(seen.matches("```").count(), 4);
        assert!(shown(&"ü".repeat(MOST_SHOWN)).len() < MOST_SHOWN + 200, "without a line end too");
    }

    #[test]
    fn sizes_are_said_in_the_largest_fitting_unit() {
        assert_eq!(human_size(512), "512 B");
        assert_eq!(human_size(1536), "1.5 KB");
        assert_eq!(human_size(5 * 1024 * 1024), "5.0 MB");
    }
}
