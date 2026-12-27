//! The tools that agents get from Hex ([`horizon_agent`]): who may call them, and the way from a call to this window.
//!
//! An agent starts `hex --mcp`, which offers the tools and passes each call on through a pipe that only this user can open.
//! Here every call has a thread of its own, and what it needs of the window is done by the window's thread between two
//! frames ([`Host::in_window`]). So a tool sees text that isn't saved yet, and its changes can be undone like any other.
//!
//! An agent that Hex started has a ticket, which says which chat it is and so what it may do. A program that somebody
//! started elsewhere has none, and only reads.

mod build;
mod change;
mod debug;
mod desk;
mod docs;
pub(super) mod fallen;
mod game;
mod history;
mod host;
mod past;
mod play;
pub(super) mod repair;
mod run;
mod run_tests;
mod scene;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender};

use horizon_agent::link::{self, Door, Link};
use horizon_agent::{Answer, Changed, Gate, Mode, catalog, server::Offer};
use serde::Deserialize;
use serde_json::{Map, Value, json};

use super::HexApp;
use super::shell::{NoticeAction, NoticeSeverity};
use crate::agentic::driver::ToolsAccess;
use crate::agentic::lasting::{About, Question, Reply};
use crate::agentic::model::{ChatState, PermissionMode, ProviderKind};
use crate::bridge::AppAction;
use crate::engine::asked::Scene;
use host::{Host, Job};

/// Where an agent finds the pipe, and what it shows there.
pub(crate) const ADDRESS: &str = "HEX_TOOLS";
pub(crate) const TICKET: &str = "HEX_TICKET";

/// What the person said to a call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Said {
    Yes,
    /// Also to all others of that kind in this chat.
    ForThisChat,
    No,
    /// One of the answers that the agent thought of.
    This(usize),
}

/// Who waits for the person.
enum Waits {
    /// A call of a tool.
    Call(Sender<Said>),
    /// The program of the chat.
    Program(Question),
}

/// What waits on a card for the person.
struct Asked {
    number: u64,
    text: String,
    chat: Option<u64>,
    answers: Vec<Said>,
    waits: Waits,
}

/// The tools' part of the window.
#[derive(Default)]
pub(super) struct AgentTools {
    host: Option<Arc<Host>>,
    jobs: Option<Receiver<Job>>,
    link: Option<Link>,
    /// Lets programs find Hex that it didn't start itself.
    door: Option<Door>,
    /// It couldn't be opened, which was said once.
    failed: bool,
    asked: Vec<Asked>,
    asked_so_far: u64,
    /// Files that are open in a language server only for the tools, the oldest first, each with its text's hash.
    opened: Vec<(PathBuf, u64)>,
    /// What a command of a language server changed that a tool runs just now, and for which chat.
    command: Option<(Option<u64>, Changed)>,
}

fn mode_of(mode: PermissionMode) -> Mode {
    match mode {
        PermissionMode::Plan => Mode::Plan,
        PermissionMode::Auto => Mode::Ask,
        PermissionMode::AcceptEdits => Mode::Edit,
        PermissionMode::Bypass => Mode::Free,
    }
}

/// The file by which Claude Code finds the tools. The address and the ticket come from the environment, so nothing in it
/// is secret and it is the same for every chat. The others hear of the tools when their session begins.
fn write_config(folder: &Path, program: &Path) -> std::io::Result<PathBuf> {
    let server = json!({
        "command": program,
        "args": ["--mcp"],
        "env": { ADDRESS: format!("${{{ADDRESS}}}"), TICKET: format!("${{{TICKET}}}") },
    });
    let file = folder.join("tools.json");
    let text = json!({ "mcpServers": { "hex": server } }).to_string();
    if std::fs::read_to_string(&file).ok().as_deref() != Some(text.as_str()) {
        std::fs::create_dir_all(folder)?;
        std::fs::write(&file, text)?;
    }
    Ok(file)
}

/// How a program that Hex didn't start gets the tools, in one line.
pub(super) fn connect_hint(exe: &Path) -> String {
    format!("claude mcp add hex -- \"{}\" --mcp", exe.display())
}

/// Where the images that tools answered with are kept for the chats.
fn images() -> Option<PathBuf> {
    super::session::rust_hex_data_dir().map(|dir| dir.join("agents").join("images"))
}

fn doors() -> Option<PathBuf> {
    super::session::rust_hex_data_dir().map(|dir| dir.join("agents").join("doors"))
}

/// `hex --mcp`: offers the tools on stdin and stdout, for the folder it is started in.
pub fn run_mcp_stdio() -> std::io::Result<()> {
    let folder = std::env::current_dir()?;
    let word = |name: &str| std::env::var(name).ok().filter(|word| !word.is_empty() && !word.starts_with("${"));
    let ticket = word(TICKET);
    let there = match word(ADDRESS) {
        Some(address) => link::hello(&address, ticket.as_deref(), &folder).map(|hello| (address, hello)),
        None => doors()
            .and_then(|doors| Door::find(&doors, &folder))
            .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, format!("open {} in Hex first", folder.display()))),
    };
    let (address, hello) = there?;
    if !hello.open {
        let why = format!("{} isn't open in Hex", folder.display());
        return Err(std::io::Error::new(std::io::ErrorKind::NotFound, why));
    }
    let call = move |tool: &str, arguments: Map<String, Value>, cancel: &horizon_agent::Cancel| {
        link::call(&address, ticket.as_deref(), &folder, tool, arguments, cancel)
            .unwrap_or_else(|why| Answer::error(format!("Hex doesn't answer any more ({why}). It may have been closed.")))
    };
    Offer::new(&hello, Arc::new(call)).serve_stdio()
}

/// What `show` is asked for.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Show {
    path: Option<String>,
    line: Option<usize>,
    /// One of the scene at `path`, or of the one that is open.
    entity: Option<String>,
    note: Option<String>,
    question: Option<String>,
}

/// The longest text that stands beside a line.
const LONGEST_NOTE: usize = 400;

impl HexApp {
    /// Once a frame: opens or closes the way in, and does what calls want of the window.
    pub(super) fn agent_tools_poll(&mut self) {
        let wanted = !self.options.no_ai && self.module_enabled(crate::modules::ModuleId::Agentic);
        if !wanted {
            if self.agent_tools.host.is_some() {
                self.agent_tools_close();
            }
            return;
        }
        let roots = self.workspace_folders();
        if roots.is_empty() && self.agent_tools.host.is_none() {
            return;
        }
        self.agent_tools_open();
        let Some(host) = self.agent_tools.host.clone() else { return };
        host.wake_with(self.tools.debug.waker());
        let modes: HashMap<u64, Mode> = self.agentic_state.fleet.chats.iter().map(|chat| (chat.id, mode_of(chat.mode))).collect();
        host.is_open(roots, self.tools.is_workspace_trusted(), &modes);
        let programs = self.settings.borrow().mcp_server;
        if programs != self.agent_tools.door.is_some() {
            let address = self.agent_tools.link.as_ref().map(|link| link.address().to_owned());
            self.agent_tools.door = address.filter(|_| programs).and_then(|address| Door::open(&doors()?, &address).ok());
        }
        self.agent_tools_work();
        let calls = host.take_calls();
        if calls > 0 {
            self.agentic_count_calls(calls);
        }
    }

    /// Does what waits for the window.
    fn agent_tools_work(&mut self) {
        while let Some(job) = self.agent_tools.jobs.as_ref().and_then(|jobs| jobs.try_recv().ok()) {
            job(self);
        }
    }

    /// Puts what the calls do into their chats, after what the programs have said before it.
    pub(super) fn agent_tools_tell(&mut self) {
        let Some(host) = &self.agent_tools.host else { return };
        for (chat, step) in host.take_steps() {
            self.agentic_step(chat, step);
        }
    }

    fn agent_tools_open(&mut self) {
        if self.agent_tools.host.is_some() || self.agent_tools.failed {
            return;
        }
        let (host, jobs) = Host::new();
        let folder = std::env::temp_dir();
        match Link::open(link::new_address(&folder), host.clone()) {
            Ok(link) => {
                let tools = &mut self.agent_tools;
                (tools.host, tools.jobs, tools.link) = (Some(host), Some(jobs), Some(link));
            }
            Err(why) => {
                self.agent_tools.failed = true;
                self.set_status(format!("Agents have no tools of Hex in this run: {why}"), true);
            }
        }
    }

    /// Nobody can call any more, and whoever still waits hears no.
    pub(super) fn agent_tools_close(&mut self) {
        let tools = std::mem::take(&mut self.agent_tools);
        let texts: Vec<String> = tools.asked.iter().map(|asked| asked.text.clone()).collect();
        self.shell_take_back(&texts);
        // Closing the pipe waits for the thread that listens there.
        self.farewell.run("hex-close-tools", move || {
            if let Some(host) = &tools.host {
                host.games.clear();
            }
            drop((tools.door, tools.link));
        });
    }

    /// The way to the tools for the program of `chat`. It ends with [`Self::agent_tools_program_ended`].
    pub(super) fn agent_tools_access(&mut self, chat: u64, mode: PermissionMode) -> Option<ToolsAccess> {
        let trusted = self.tools.is_workspace_trusted();
        let host = self.agent_tools.host.clone()?;
        let address = self.agent_tools.link.as_ref()?.address().to_owned();
        let program = std::env::current_exe().ok()?;
        // The program of a test isn't Hex, which may stand beside it.
        #[cfg(test)]
        let program = Some(program.with_file_name(format!("hex-ide{}", std::env::consts::EXE_SUFFIX))).filter(|hex| hex.is_file()).unwrap_or(program);
        let folder = super::session::rust_hex_data_dir()?.join("agents");
        let config = write_config(&folder, &program).ok()?;
        let mut gate = Gate::new(mode_of(mode), trusted);
        if self.agentic_repairs(chat) {
            // The person has allowed it with the repair.
            ["play", "run_tests"].into_iter().filter_map(catalog::find).for_each(|tool| gate.allow(tool));
        }
        let ticket = host.new_ticket(chat, gate);
        Some(ToolsAccess { program, config, address, ticket, trusted })
    }

    /// The program of a chat has ended, so nobody calls for it any more.
    pub(super) fn agent_tools_program_ended(&mut self, chat: u64) {
        if let Some(host) = &self.agent_tools.host {
            host.forget_tickets(chat);
        }
    }

    /// The turn of a chat is over, so nobody waits for an answer in it.
    pub(super) fn agent_tools_turn_ended(&mut self, chat: u64) {
        let (gone, stay): (Vec<_>, Vec<_>) = std::mem::take(&mut self.agent_tools.asked).into_iter().partition(|asked| asked.chat == Some(chat));
        self.agent_tools.asked = stay;
        let texts: Vec<String> = gone.into_iter().map(|asked| asked.text).collect();
        self.shell_take_back(&texts);
    }

    /// The process of the game that a chat plays.
    #[cfg(test)]
    pub(super) fn agent_tools_process(&self, chat: u64) -> Option<u32> {
        self.agent_tools.host.as_ref()?.games.process_of(chat)
    }

    /// The card that waits longest for the person, its last answer, which is a no, and whether the program of the chat
    /// wants to run a command of its own.
    #[cfg(test)]
    pub(super) fn agent_tools_question(&self) -> Option<(u64, usize, bool)> {
        let command = |asked: &Asked| matches!(&asked.waits, Waits::Program(Question { about: About::Command(_), .. }));
        self.agent_tools.asked.first().map(|asked| (asked.number, asked.answers.len() - 1, command(asked)))
    }

    // -- questions -----------------------------------------------------------------------

    /// Puts a call on a card that stays until the person has answered. Gives the number of the question.
    fn agent_tools_ask(&mut self, chat: Option<u64>, wants: &str, once: bool, reply: Sender<Said>) -> u64 {
        let mut buttons = vec![("Allow".to_owned(), Said::Yes)];
        if once && chat.is_some() {
            buttons.push(("Allow in This Chat".to_owned(), Said::ForThisChat));
        }
        buttons.push(("Don't Allow".to_owned(), Said::No));
        self.agent_tools_card(chat, &format!("wants to {wants}."), &buttons, Waits::Call(reply))
    }

    /// Puts a question of the chat's program on a card.
    pub(super) fn agent_tools_ask_for(&mut self, chat: u64, question: Question) {
        let button = |label: &str, said| (label.to_owned(), said);
        let buttons = match &question.about {
            About::Files | About::Command(_) => {
                vec![button("Allow", Said::Yes), button("Allow in This Chat", Said::ForThisChat), button("Don't Allow", Said::No)]
            }
            About::Once => vec![button("Allow", Said::Yes), button("Don't Allow", Said::No)],
            About::Begin => vec![button("Begin", Said::Yes), button("Not Yet", Said::No)],
            About::Choice(labels) => labels.iter().enumerate().map(|(at, label)| button(label, Said::This(at))).collect(),
        };
        let says = if question.says.ends_with(['?', '.', '!']) { question.says.clone() } else { format!("{}.", question.says) };
        self.agent_tools_card(Some(chat), &says, &buttons, Waits::Program(question));
    }

    fn agent_tools_card(&mut self, chat: Option<u64>, says: &str, buttons: &[(String, Said)], waits: Waits) -> u64 {
        let who = chat.and_then(|chat| self.agentic_state.fleet.chat(chat)).map_or("A program outside of Hex", |chat| match chat.provider {
            ProviderKind::Local => "The local model",
            other => other.title(),
        });
        let text = format!("{who} {says}");
        self.agent_tools.asked_so_far += 1;
        let number = self.agent_tools.asked_so_far;
        let answer = |answer| AppAction::AnswerAgent { question: number, answer };
        let actions = buttons.iter().enumerate().map(|(at, (label, _))| NoticeAction::new(label.clone(), answer(Some(at)))).collect();
        let answers = buttons.iter().map(|(_, said)| *said).collect();
        self.agent_tools.asked.push(Asked { number, text: text.clone(), chat, answers, waits });
        self.shell_ask(NoticeSeverity::Warning, text, actions, Some(answer(None)));
        self.agent_tools_waits(chat, true);
        number
    }

    /// A button of the card, or `None` when it was closed, which is a no.
    pub(super) fn agent_tools_answer(&mut self, question: u64, answer: Option<usize>) {
        let Some(asked) = self.agent_tools_take_question(question) else { return };
        let said = answer.and_then(|at| asked.answers.get(at)).copied().unwrap_or(Said::No);
        match asked.waits {
            Waits::Call(reply) => {
                let _ = reply.send(said);
            }
            Waits::Program(question) => {
                let reply = match said {
                    Said::Yes | Said::ForThisChat => Reply::Yes,
                    Said::No => Reply::No,
                    Said::This(at) => Reply::This(at),
                };
                if let Some(chat) = asked.chat {
                    self.agentic_answer_program(chat, &question, &reply, said == Said::ForThisChat);
                }
            }
        }
    }

    /// The program of a chat doesn't wait for this answer any more.
    pub(super) fn agent_tools_withdraw(&mut self, chat: u64, number: u64) {
        let of_it = |asked: &&Asked| asked.chat == Some(chat) && matches!(&asked.waits, Waits::Program(question) if question.number == number);
        if let Some(card) = self.agent_tools.asked.iter().find(of_it).map(|asked| asked.number) {
            self.agent_tools_forget_question(card);
        }
    }

    fn agent_tools_take_question(&mut self, question: u64) -> Option<Asked> {
        let at = self.agent_tools.asked.iter().position(|asked| asked.number == question)?;
        let asked = self.agent_tools.asked.remove(at);
        if self.agent_tools.asked.iter().all(|other| other.chat != asked.chat) {
            self.agent_tools_waits(asked.chat, false);
        }
        Some(asked)
    }

    /// Nobody waits for the answer any more.
    fn agent_tools_forget_question(&mut self, question: u64) {
        if let Some(asked) = self.agent_tools_take_question(question) {
            self.shell_take_back(&[asked.text]);
        }
    }

    /// The chat says that it waits for the person, or that it goes on.
    fn agent_tools_waits(&mut self, chat: Option<u64>, waits: bool) {
        let (from, to) = if waits { (ChatState::Working, ChatState::Waiting) } else { (ChatState::Waiting, ChatState::Working) };
        if let Some(chat) = chat.and_then(|chat| self.agentic_state.fleet.chat_mut(chat)).filter(|chat| chat.state == from) {
            chat.state = to;
            self.agentic_state.dirty = true;
        }
    }

    // -- showing -------------------------------------------------------------------------

    /// Opens a file for the person at a line, or puts a note or a question beside it.
    fn agent_tools_show(&mut self, chat: Option<u64>, path: Option<PathBuf>, asked: &Show) -> Result<String, String> {
        let folders = self.agent_tools.host.as_ref().map(|host| host.folders()).unwrap_or_default();
        let path = path.or_else(|| asked.entity.as_ref().and(self.engine_open_document()));
        let Some(path) = path else {
            return Err("Which file? Give path, and line if you mean one.".to_owned());
        };
        let line = match &asked.entity {
            Some(entity) => self.agent_scene(&path)?.line_of(entity)?,
            None => asked.line.unwrap_or(1).max(1),
        };
        let shown = format!("{}:{line}", folders.show(&path));
        let beside = |text: &Option<String>| {
            let text = text.as_deref().map(str::trim).filter(|text| !text.is_empty())?;
            Some(text.chars().take(LONGEST_NOTE).collect::<String>())
        };
        if let Some(question) = beside(&asked.question) {
            if !self.agentic_question_asked(chat, path, line, question) {
                return Err("There is no chat to ask in. Ask in your answer.".to_owned());
            }
            return Ok(format!("The question stands beside {shown}. The answer comes as the person's next message, so end your turn when you need it to go on."));
        }
        let note = beside(&asked.note);
        if let Some(note) = &note {
            self.agentic_note(chat, path.clone(), line, note.clone());
        }
        // An entity is shown in the scene, if the person has the scenes in front of them.
        if asked.entity.is_none() || !self.engine_show_chosen(&path, Some(line - 1)) {
            self.queue.push(AppAction::OpenFileAt { path, line: line - 1, column: 0 });
        }
        Ok(format!("{shown} is open in front of the person{}.", if note.is_some() { ", with your note beside it" } else { "" }))
    }

    /// A scene or prefab with the text that it has in the window or, if it isn't open, on the disk.
    fn agent_scene(&mut self, path: &Path) -> Result<Scene, String> {
        let text = match self.agent_unsaved_text(path) {
            Some(text) => text,
            None => desk::read_disk(path)?,
        };
        let root = self.workspace_folders().into_iter().find(|root| path.starts_with(root));
        Scene::read(root.as_deref().or(path.parent()).unwrap_or(path), path, &text)
    }
}
