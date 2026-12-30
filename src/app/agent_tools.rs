//! The tools that agents get from Hex ([`horizon_agent`]): who may call them, and the way from a call to this window.
//!
//! An agent starts `hex --mcp`, which offers the tools and passes each call on through a pipe that only this user can open.
//! Here every call has a thread of its own, and what it needs of the window is done by the window's thread between two
//! frames ([`Host::in_window`]). So a tool sees text that isn't saved yet, and its changes can be undone like any other.
//!
//! The pipe is there while an agent's program runs, and not before or after. Each of them has a ticket, a secret word made
//! for it, which says which chat it is and so what it may do. Nobody hears anything without one. A program that somebody
//! started elsewhere finds a ticket only while the person lets such programs in, and with that one it only reads.

mod agents;
mod build;
mod change;
mod databases;
mod debug;
mod desk;
mod docs;
pub(super) mod fallen;
mod game;
mod history;
mod host;
mod look;
mod past;
mod play;
pub(super) mod repair;
mod run;
mod run_tests;
mod scene;
mod touched;
mod world;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender};

use horizon_agent::link::{self, Door, Found, Link};
use horizon_agent::{Answer, Changed, Gate, Mode, catalog, server::Offer};
use horizon_ui::chat::ChatQuestion;
use horizon_ui::settings::model::capitalised;
use serde::Deserialize;
use serde_json::{Map, Value, json};

pub(in crate::app) use change::what_changed;
pub(in crate::app) use host::Caller;

use super::HexApp;
use super::agentic::by_hand::{Asks, Kind};
use super::shell::{NoticeAction, NoticeSeverity};
use crate::agentic::driver::ToolsAccess;
use crate::agentic::lasting::{About, Question, Reply};
use crate::agentic::model::{Chat, ChatState, PermissionMode, ProviderKind};
use crate::bridge::AppAction;
use crate::engine::asked::Scene;
use crate::words::joined;
use host::{Host, Job};

/// Where an agent finds the pipe, and what it shows there.
pub(crate) const ADDRESS: &str = "HEX_TOOLS";
pub(crate) const TICKET: &str = "HEX_TICKET";

/// The setting that lets programs in that Hex didn't start.
pub(crate) const LETS_OTHERS_IN: &str = "Let Other Programs Use Hex's Tools";

/// What the person said to a call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Said {
    Yes,
    /// Also to all others of that kind in this chat.
    ForThisChat,
    /// Also to all commands of that kind in this project, for good.
    Always,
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

/// What waits for the person.
struct Asked {
    number: u64,
    /// What it wants, without who it is, such as "wants to run `git push`".
    wants: String,
    /// The same as a sentence on a card.
    text: String,
    /// The chat whose program waits.
    chat: Option<u64>,
    /// Who wants it: that chat, or an agent that runs in its program.
    by: Option<u64>,
    /// The number of the call, if it is one of a tool.
    call: u64,
    /// How it stands in the chat.
    view: ChatQuestion,
    /// What the answers there mean.
    answers: Vec<Said>,
    waits: Waits,
    /// It is on a card, because its chat isn't in front.
    on_card: bool,
}

/// The command that shows the chat of a question, with its number behind it.
pub(super) const SHOW_QUESTION: &str = "agentic.show_question.";

/// What a yes for changes covers.
pub(super) const ALL_CHANGES: &str = "all changes";

/// An answer as a button, with what it covers as its tooltip.
type Choice = (String, String, Said);

fn choice(label: &str, covers: &str, said: Said) -> Choice {
    (label.to_owned(), covers.to_owned(), said)
}

fn no() -> Choice {
    choice("No", "The agent hears that you said no, and goes on without it", Said::No)
}

/// Who asks in a chat that has only one agent.
const THE_AGENT: &str = "the agent";

/// `wants` goes on after "to", such as `run the tests`.
fn may(who: &str, wants: &str) -> String {
    format!("Allow {who} to {wants}?")
}

/// How a question of an agent's program stands in the chat: what it asks, the command it is about, and what it says about that.
fn asks_about(question: &Question) -> [String; 3] {
    let (says, because) = question.says.split_once(". Reason: ").unwrap_or((&question.says, ""));
    let because = if because.is_empty() { String::new() } else { format!("Reason: {because}") };
    match &question.about {
        About::Command(command) => [may(THE_AGENT, "run this command"), command.clone(), because],
        About::Begin => ["The agent has a plan. Allow it to begin?".to_owned(), String::new(), "It asks before it changes or runs something.".to_owned()],
        _ => {
            let asks = match says.strip_prefix("wants to ") {
                Some(wants) => may(THE_AGENT, wants),
                None => says.strip_prefix("asks: ").unwrap_or(says).to_owned(),
            };
            [asks, String::new(), because]
        }
    }
}

/// Who wants what, as a sentence for a card, which has no letters of its own for code.
fn sentence(who: &str, wants: &str) -> String {
    let end = if wants.ends_with(['?', '.', '!']) { "" } else { "." };
    format!("{who} {}{end}", wants.replace('`', ""))
}

/// What an agent asks as it stands in the chat it works for, where another one could be meant by "the agent".
fn asked_by(name: &str, asks: &str) -> String {
    let name = format!("\u{201c}{name}\u{201d}");
    let begins = format!("Allow {THE_AGENT} to ");
    match asks.strip_prefix(&begins).and_then(|asks| asks.strip_suffix('?')) {
        Some(wants) => may(&name, wants),
        None => format!("{name} asks: {asks}"),
    }
}

/// The tools' part of the window.
#[derive(Default)]
pub(super) struct AgentTools {
    host: Option<Arc<Host>>,
    jobs: Option<Receiver<Job>>,
    /// The way in. It is there while somebody has a ticket.
    link: Option<Link>,
    /// Lets programs find Hex that it didn't start itself.
    door: Option<Door>,
    /// Such programs are let in, as the settings said when they were last looked at.
    lets_others_in: bool,
    /// What a Hex left behind that ended in a crash is gone, so that no address or ticket stays on the disk.
    is_cleared: bool,
    /// Agents go without the tools in this run. The way in couldn't be opened, which was said once, or it was taken away.
    without: bool,
    asked: Vec<Asked>,
    asked_so_far: u64,
    /// Files that are open in a language server only for the tools, the oldest first, each with its text's hash.
    opened: Vec<(PathBuf, u64)>,
    /// What a command of a language server changed that a tool runs just now, and for which chat.
    command: Option<(host::Caller, Changed)>,
}

fn mode_of(mode: PermissionMode) -> Mode {
    match mode {
        PermissionMode::Plan => Mode::Plan,
        PermissionMode::Auto => Mode::Ask,
        PermissionMode::AcceptEdits => Mode::Edit,
        PermissionMode::Judged => Mode::Judged,
        PermissionMode::Bypass => Mode::Free,
    }
}

/// The file by which Claude Code finds the tools. The address and the ticket come from the environment, so nothing in it
/// is secret and it is the same for every chat. The others hear of the tools when their session begins. Claude Code would show its model
/// only the names of the tools and let it ask for the rest, which costs a round before the first of them.
fn write_config(folder: &Path, program: &Path) -> std::io::Result<PathBuf> {
    let server = json!({
        "command": program,
        "args": ["--mcp"],
        "alwaysLoad": true,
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

/// How a program that Hex didn't start gets the tools, in one line. `let_in` is whether the settings allow it.
fn connect_hint(exe: &Path, let_in: bool) -> String {
    let first = if let_in { String::new() } else { format!("Switch on \u{201c}{LETS_OTHERS_IN}\u{201d} in the settings first. Then: ") };
    format!("{first}claude mcp add hex -- \"{}\" --mcp", exe.display())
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
    let not_there = |why: String| std::io::Error::new(std::io::ErrorKind::NotFound, why);
    let Found { address, ticket, hello } = match word(ADDRESS).zip(word(TICKET)) {
        Some((address, ticket)) => link::hello(&address, &ticket, &folder).map(|hello| Found { address, ticket, hello })?,
        None => doors()
            .and_then(|doors| Door::find(&doors, &folder))
            .ok_or_else(|| not_there(format!("open {} in Hex first, and switch on \u{201c}{LETS_OTHERS_IN}\u{201d} in its settings", folder.display())))?,
    };
    if !hello.open {
        return Err(not_there(format!("the agent that this was started for has ended, or {} isn't open in Hex any more", folder.display())));
    }
    let call = move |tool: &str, arguments: Map<String, Value>, cancel: &horizon_agent::Cancel| {
        link::call(&address, &ticket, &folder, tool, arguments, cancel)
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
    /// A file as agents and their chats call it.
    pub(super) fn agent_tools_shown(&self, path: &Path) -> String {
        self.agent_tools.host.as_ref().map(|host| host.folders()).unwrap_or_default().show(path)
    }

    /// The line that gives the tools to a program that Hex didn't start.
    pub(super) fn agent_tools_connect_hint(&self) -> Option<String> {
        Some(connect_hint(&std::env::current_exe().ok()?, self.settings.borrow().tools_for_other_programs))
    }

    /// Once a frame: what is open here and what each chat may do now, and what calls want of the window.
    pub(super) fn agent_tools_poll(&mut self) {
        if !std::mem::replace(&mut self.agent_tools.is_cleared, true)
            && let Some(doors) = doors()
        {
            Door::clear(&doors);
        }
        if !self.module_enabled(crate::modules::ModuleId::Agentic) {
            if self.agent_tools.host.is_some() {
                self.agent_tools_close();
            }
            return;
        }
        let roots = self.workspace_folders();
        if roots.is_empty() && self.agent_tools.host.is_none() {
            return;
        }
        let host = self.agent_tools_host();
        host.wake_with(self.tools.debug.waker());
        let modes: HashMap<u64, Mode> = self.agentic_state.fleet.chats.iter().map(|chat| (chat.id, mode_of(chat.mode))).collect();
        // An agent that Hex runs may do what was allowed in the chats that it works for.
        let fleet = &self.agentic_state.fleet;
        let above = fleet.chats.iter().filter(|chat| chat.is_helper()).map(|chat| (chat.id, fleet.line_of(chat.id)[1..].to_vec())).collect();
        host.is_open(roots, self.tools.is_workspace_trusted(), &modes, above);
        self.agent_tools_let_others_in(&host);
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

    fn agent_tools_host(&mut self) -> Arc<Host> {
        if let Some(host) = &self.agent_tools.host {
            return host.clone();
        }
        let (host, jobs) = Host::new();
        (self.agent_tools.host, self.agent_tools.jobs) = (Some(host.clone()), Some(jobs));
        host
    }

    /// The address of the way in, which is opened for the first who needs it.
    fn agent_tools_address(&mut self) -> Option<String> {
        if self.agent_tools.link.is_none() && !self.agent_tools.without {
            let host = self.agent_tools.host.clone()?;
            match Link::open(link::new_address(&std::env::temp_dir()), host) {
                Ok(link) => self.agent_tools.link = Some(link),
                Err(why) => {
                    self.agent_tools.without = true;
                    self.set_status(format!("Agents have no tools of Hex in this run: {why}"), true);
                }
            }
        }
        self.agent_tools.link.as_ref().map(|link| link.address().to_owned())
    }

    /// Lets programs in that Hex didn't start, or shuts them out, when the person has changed the setting.
    fn agent_tools_let_others_in(&mut self, host: &Host) {
        let wanted = self.settings.borrow().tools_for_other_programs;
        if wanted == std::mem::replace(&mut self.agent_tools.lets_others_in, wanted) {
            return;
        }
        self.agent_tools.door = None;
        let Some(ticket) = host.lets_others_in(wanted) else { return };
        let Some((address, doors)) = self.agent_tools_address().zip(doors()) else { return };
        match Door::open(&doors, &address, &ticket) {
            Ok(door) => self.agent_tools.door = Some(door),
            Err(why) => self.set_status(format!("Other programs can't find the tools of Hex: {why}"), true),
        }
    }

    /// Closes the way in once nobody has a ticket any more.
    pub(super) fn agent_tools_shut(&mut self) {
        if self.agent_tools.link.is_some() && self.agent_tools.host.as_ref().is_none_or(|host| !host.has_tickets()) {
            let link = self.agent_tools.link.take();
            self.farewell.run("hex-close-tools", move || drop(link));
        }
    }

    /// Nobody can call any more, and whoever still waits hears no.
    pub(super) fn agent_tools_close(&mut self) {
        let tools = std::mem::take(&mut self.agent_tools);
        self.agent_tools_mark();
        let texts: Vec<String> = tools.asked.into_iter().map(|asked| asked.text).collect();
        self.shell_take_back(&texts);
        drop(tools.door);
        // Closing the pipe waits for the thread that listens there.
        self.farewell.run("hex-close-tools", move || {
            if let Some(host) = &tools.host {
                host.games.clear();
            }
            drop(tools.link);
        });
    }

    /// The way to the tools for the program of `chat`. It ends with [`Self::agent_tools_program_ended`].
    pub(super) fn agent_tools_access(&mut self, chat: u64, mode: PermissionMode) -> Option<ToolsAccess> {
        let trusted = self.tools.is_workspace_trusted();
        let host = self.agent_tools.host.clone()?;
        let address = self.agent_tools_address()?;
        let program = std::env::current_exe().ok()?;
        // The program of a test, or one that uses Hex by itself, isn't Hex, which may stand beside it.
        let program = Some(program.with_file_name(format!("hex-ide{}", std::env::consts::EXE_SUFFIX))).filter(|hex| hex.is_file()).unwrap_or(program);
        let folder = super::session::rust_hex_data_dir()?.join("agents");
        let config = write_config(&folder, &program).ok()?;
        let mut gate = Gate::new(mode_of(mode), trusted);
        if self.agentic_repairs(chat) {
            // The person has allowed it with the repair.
            ["play", "run_tests"].into_iter().filter_map(catalog::find).for_each(|tool| gate.allow(tool, horizon_agent::Does::Run));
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
        if let Some(host) = &self.agent_tools.host {
            host.request_ended(chat);
        }
        self.agent_tools_nobody_waits(|asked| asked.chat == Some(chat));
    }

    /// The same for an agent that runs in the program of its chat.
    pub(super) fn agent_tools_agent_ended(&mut self, agent: u64) {
        self.agent_tools_nobody_waits(|asked| asked.by == Some(agent));
    }

    fn agent_tools_nobody_waits(&mut self, is_it: impl Fn(&Asked) -> bool) {
        let (gone, stay): (Vec<_>, Vec<_>) = std::mem::take(&mut self.agent_tools.asked).into_iter().partition(is_it);
        self.agent_tools.asked = stay;
        self.agent_tools_mark();
        let texts: Vec<String> = gone.into_iter().map(|asked| asked.text).collect();
        self.agent_tools_take_cards(&texts);
    }

    /// Whether anything of the server for agents is there, for those that Hex runs or for others.
    #[cfg(test)]
    pub(super) fn agent_tools_are_open(&self) -> bool {
        let tools = &self.agent_tools;
        tools.host.is_some() || tools.link.is_some() || tools.door.is_some()
    }

    /// The process of the game that a chat plays.
    #[cfg(test)]
    pub(super) fn agent_tools_process(&self, chat: u64) -> Option<u32> {
        self.agent_tools.host.as_ref()?.games.process_of(chat)
    }

    /// The questions that wait for the person, the oldest first.
    pub(super) fn agent_tools_questions(&self) -> Vec<Asks> {
        let kind = |asked: &Asked| match &asked.waits {
            Waits::Call(_) => Kind::Tool,
            Waits::Program(question) => match &question.about {
                About::Files => Kind::Files,
                About::Command(_) => Kind::Command,
                About::Once => Kind::Other,
                About::Begin => Kind::Plan,
                About::Choice(_) => Kind::Choice,
            },
        };
        let asks = |asked: &Asked| Asks {
            number: asked.number,
            chat: asked.chat,
            kind: kind(asked),
            says: asked.text.clone(),
            code: asked.view.code.clone(),
            answers: asked.view.answers.iter().map(|(label, _)| label.clone()).collect(),
            has_no: asked.view.has_no,
        };
        self.agent_tools.asked.iter().map(asks).collect()
    }

    /// An agent works from now on as it would without Hex.
    pub(super) fn agent_tools_take_away(&mut self) {
        (self.agent_tools.without, self.agent_tools.link) = (true, None);
    }

    /// Where the tools can be reached now, if they can.
    #[cfg(test)]
    pub(super) fn agent_tools_way_in(&self) -> Option<&str> {
        self.agent_tools.link.as_ref().map(Link::address)
    }

    // -- questions -----------------------------------------------------------------------

    /// Puts a call to the person, who answers it when they want to. Gives the number of the question.
    /// `kind` is what else a yes for the rest of the chat would cover, if there is one, and `about` what the person has to know.
    fn agent_tools_ask(&mut self, chat: Option<u64>, call: u64, [wants, about]: [&str; 2], kind: Option<&str>, reply: Sender<Said>) -> u64 {
        let mut answers = vec![choice("Allow", "Only this time", Said::Yes)];
        if let Some((chat, kind)) = chat.zip(kind) {
            // One that runs in the program of its chat comes in the same way as the chat, so a yes is for both.
            answers.push(self.agent_tools_keeps(chat, kind));
        }
        answers.push(no());
        // What it would run in the game stands behind a colon.
        let (asks, code) = wants.split_once(": ").unwrap_or((wants, ""));
        let by = chat.map(|chat| self.agentic_state.calls.get(&chat).and_then(|calls| calls.who(call)).unwrap_or(chat));
        // On a card there is only one text, and whoever says yes there has to know the same.
        let all = if about.is_empty() { format!("wants to {wants}") } else { format!("wants to {wants}. {about}") };
        self.agent_tools_put([chat, by], call, &all, [may(THE_AGENT, asks), code.to_owned(), about.to_owned()], answers, Waits::Call(reply))
    }

    /// It turned out which agent makes a call that may be waiting for the person.
    pub(super) fn agent_tools_call_is_of(&mut self, call: u64, by: u64) {
        let is_it = |asked: &&mut Asked| asked.call == call && matches!(asked.waits, Waits::Call(_));
        let Some(asked) = self.agent_tools.asked.iter_mut().find(is_it) else { return };
        let before = asked.by.replace(by);
        let (on_card, text) = (std::mem::take(&mut asked.on_card), asked.text.clone());
        let named = self.agent_tools_named(Some(by), None);
        if let Some(asked) = self.agent_tools.asked.iter_mut().find(is_it) {
            asked.text = sentence(&named, &asked.wants);
        }
        if on_card {
            self.shell_take_back(&[text]);
        }
        if self.agent_tools.asked.iter().all(|other| other.by != before) {
            self.agent_tools_waits(before, false);
        }
        self.agent_tools_waits(Some(by), true);
        self.agent_tools_mark();
        self.agent_tools_cards();
    }

    /// Who asks, as a sentence begins with it. `seen_from` is the chat in which it is read.
    fn agent_tools_named(&self, by: Option<u64>, seen_from: Option<u64>) -> String {
        let Some(chat) = by.and_then(|by| self.agentic_state.fleet.chat(by)) else { return "A program outside of Hex".to_owned() };
        match chat.provider {
            _ if chat.is_helper() && seen_from != Some(chat.id) => format!("\u{201c}{}\u{201d}", chat.title),
            ProviderKind::Local => "The local model".to_owned(),
            other => other.title().to_owned(),
        }
    }

    /// The yes that holds until the chat or Hex is closed, for a kind such as `the tests`.
    fn agent_tools_keeps(&self, by: u64, kind: &str) -> Choice {
        let title: Vec<String> = kind.split(' ').map(|word| if word == "the" { word.to_owned() } else { capitalised(word) }).collect();
        let (title, kind) = (title.join(" "), capitalised(kind));
        if self.agentic_state.fleet.chat(by).is_some_and(Chat::is_helper) {
            choice(&format!("Allow {title} for This Agent"), &format!("{kind} by this agent and those that it starts, until the chat or Hex is closed"), Said::ForThisChat)
        } else {
            choice(&format!("Allow {title} in This Chat"), &format!("{kind} in this chat and by its agents, until it or Hex is closed"), Said::ForThisChat)
        }
    }

    /// Puts a question of the chat's program to the person, for the chat or for `by`, one of its agents.
    pub(super) fn agent_tools_ask_for(&mut self, chat: u64, by: u64, question: Question) {
        let mut asks = asks_about(&question);
        let answers = match &question.about {
            About::Files => {
                vec![choice("Allow", "Only these changes", Said::Yes), self.agent_tools_keeps(by, ALL_CHANGES), no()]
            }
            About::Command(command) => {
                let folder = self.primary_root().map(|folder| folder.display().to_string());
                if let Some(folder) = folder.as_ref().filter(|_| asks[2].is_empty()) {
                    asks[2] = format!("In {folder}");
                }
                let mut answers = vec![choice("Run It Once", "Only this time", Said::Yes)];
                if let (Some(families), Some(folder)) = (self.agentic_families(command), folder) {
                    let all = joined(&families, "and");
                    let covers = format!(
                        "Every {all} with whatever stands behind it, for all agents in {folder}, also when Hex is started again. To revoke: \"Agents: Revoke Allowed Commands in This Project\"."
                    );
                    answers.push((format!("Always Run {all} Here"), covers, Said::Always));
                }
                answers.push(no());
                answers
            }
            About::Once => vec![choice("Allow", "Only this time", Said::Yes), no()],
            About::Begin => vec![choice("Begin", "It works on the plan, and asks before it changes or runs something", Said::Yes), choice("Not Yet", "It goes on planning", Said::No)],
            About::Choice(labels) => labels.iter().enumerate().map(|(at, label)| choice(label, "", Said::This(at))).collect(),
        };
        let wants = question.says.clone();
        self.agent_tools_put([Some(chat), Some(by)], 0, &wants, asks, answers, Waits::Program(question));
    }

    fn agent_tools_put(&mut self, [chat, by]: [Option<u64>; 2], call: u64, wants: &str, asks: [String; 3], answers: Vec<Choice>, waits: Waits) -> u64 {
        let text = sentence(&self.agent_tools_named(by, None), wants);
        self.agent_tools.asked_so_far += 1;
        let number = self.agent_tools.asked_so_far;
        let [asks, code, about] = asks;
        let has_no = answers.last().is_some_and(|(_, _, said)| *said == Said::No);
        let said = answers.iter().map(|(_, _, said)| *said).collect();
        let view = ChatQuestion { id: number, asks, code, about, answers: answers.into_iter().map(|(label, covers, _)| (label, covers)).collect(), has_no };
        self.agent_tools.asked.push(Asked { number, wants: wants.to_owned(), text, chat, by, call, view, answers: said, waits, on_card: false });
        self.agent_tools_waits(by, true);
        self.agent_tools_mark();
        self.agentic_state.dirty = true;
        self.agent_tools_cards();
        number
    }

    /// A question stands in its chat, and the one of an agent also in those that it works for. As long as something else is in
    /// front, it is on a card too, with the shortest yes, the way to the chat and the no.
    pub(super) fn agent_tools_cards(&mut self) {
        let in_front = self.agentic_state.fleet.selected.filter(|_| self.agentic_is_active());
        let seen_there: Vec<Option<u64>> = in_front.into_iter().flat_map(|chat| std::iter::once(chat).chain(self.agentic_state.fleet.agents_of(chat))).map(Some).collect();
        let is_seen = |asked: &Asked| seen_there.contains(&asked.by);
        let seen: Vec<String> = self.agent_tools.asked.iter().filter(|asked| asked.on_card && is_seen(asked)).map(|asked| asked.text.clone()).collect();
        if !seen.is_empty() {
            self.agent_tools_take_cards(&seen);
        }
        let mut cards = Vec::new();
        for asked in self.agent_tools.asked.iter_mut().filter(|asked| !asked.on_card && !is_seen(asked)) {
            asked.on_card = true;
            let answer = |answer| AppAction::AnswerAgent { question: asked.number, answer };
            let button = |at: usize| NoticeAction::new(asked.view.answers[at].0.clone(), answer(Some(at)));
            let show = asked.by.map(|_| NoticeAction::new("Show Chat", AppAction::RunCommand(format!("{SHOW_QUESTION}{}", asked.number))));
            let last = asked.answers.len() - 1;
            let actions: Vec<NoticeAction> = if asked.view.has_no {
                [button(0)].into_iter().chain(show).chain([button(last)]).collect()
            } else {
                show.into_iter().chain((0..=last).map(button)).collect()
            };
            cards.push((asked.text.clone(), actions, answer(None), asked.view.has_no));
        }
        for (text, actions, closed, has_no) in cards {
            if has_no {
                let no = actions.len().saturating_sub(1);
                self.shell_ask_carefully(text, actions, no, closed);
            } else {
                self.shell_ask(NoticeSeverity::Info, text, actions, Some(closed));
            }
        }
    }

    /// Takes cards away. Two questions can say the same, and the other one gets its card anew.
    fn agent_tools_take_cards(&mut self, texts: &[String]) {
        self.shell_take_back(texts);
        for asked in self.agent_tools.asked.iter_mut().filter(|asked| texts.contains(&asked.text)) {
            asked.on_card = false;
        }
    }

    /// Shows the chat that a card asks for.
    pub(super) fn agent_tools_show_question(&mut self, question: &str) {
        let of_it = |asked: &&mut Asked| question.parse() == Ok(asked.number);
        // The card went with the press of its button.
        let chat = self.agent_tools.asked.iter_mut().find(of_it).and_then(|asked| {
            asked.on_card = false;
            asked.by
        });
        if let Some(chat) = chat {
            self.agentic_show_chat(chat);
        }
    }

    /// The questions that stand in a chat, the oldest first, with those of its agents, which say who asks.
    pub(super) fn agent_tools_asks(&self, chat: u64) -> Vec<ChatQuestion> {
        let agents = self.agentic_state.fleet.agents_of(chat);
        let stands = |asked: &&Asked| asked.by.is_some_and(|by| by == chat || agents.contains(&by));
        let shown = |asked: &Asked| {
            let mut view = asked.view.clone();
            if let Some(by) = asked.by.and_then(|by| self.agentic_state.fleet.chat(by)).filter(|by| by.is_helper()) {
                view.asks = asked_by(&by.title, &view.asks);
            }
            view
        };
        self.agent_tools.asked.iter().filter(stands).map(shown).collect()
    }

    /// What a chat waits for, for its row in the list. It is the oldest question, as on the card.
    pub(super) fn agent_tools_wants(&self, chat: u64) -> Option<String> {
        self.agent_tools.asked.iter().find(|asked| asked.by == Some(chat)).map(|asked| asked.wants.replace('`', ""))
    }

    /// How many more questions of the chat wait behind the oldest one.
    pub(super) fn agent_tools_behind(&self, chat: u64) -> usize {
        self.agent_tools.asked.iter().filter(|asked| asked.by == Some(chat)).count().saturating_sub(1)
    }

    /// An answer by its place, or `None` when the card was closed, which is a no.
    pub(super) fn agent_tools_answer(&mut self, question: u64, answer: Option<usize>) {
        let Some(asked) = self.agent_tools_take_question(question) else { return };
        let said = answer.and_then(|at| asked.answers.get(at)).copied().unwrap_or(Said::No);
        match asked.waits {
            Waits::Call(reply) => {
                let _ = reply.send(said);
            }
            Waits::Program(question) => {
                let reply = match said {
                    Said::Yes | Said::ForThisChat | Said::Always => Reply::Yes,
                    Said::No => Reply::No,
                    Said::This(at) => Reply::This(at),
                };
                if let (Said::Always, About::Command(command)) = (said, &question.about) {
                    self.agentic_always_run(command);
                }
                if let (Some(chat), Some(by)) = (asked.chat, asked.by) {
                    self.agentic_answer_program(chat, by, &question, &reply, said == Said::ForThisChat);
                }
            }
        }
    }

    /// Sends the command back that the program of a chat asks about, with the reason.
    pub(super) fn agent_tools_send_back(&mut self, question: u64, why: &str) {
        let Some(asked) = self.agent_tools_take_question(question) else { return };
        match asked.waits {
            Waits::Call(reply) => drop(reply.send(Said::No)),
            Waits::Program(question) => {
                if let (Some(chat), Some(by)) = (asked.chat, asked.by) {
                    self.agentic_answer_program(chat, by, &question, &Reply::Because(why.to_owned()), false);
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
        self.agentic_state.dirty = true;
        if asked.on_card {
            self.agent_tools_take_cards(std::slice::from_ref(&asked.text));
        }
        if self.agent_tools.asked.iter().all(|other| other.by != asked.by) {
            self.agent_tools_waits(asked.by, false);
        }
        self.agent_tools_mark();
        Some(asked)
    }

    /// Nobody waits for the answer any more.
    fn agent_tools_forget_question(&mut self, question: u64) {
        let _ = self.agent_tools_take_question(question);
    }

    /// The chat says that it waits for the person, or that it goes on.
    fn agent_tools_waits(&mut self, chat: Option<u64>, waits: bool) {
        let (from, to) = if waits { (ChatState::Working, ChatState::Waiting) } else { (ChatState::Waiting, ChatState::Working) };
        if let Some(chat) = chat.and_then(|chat| self.agentic_state.fleet.chat_mut(chat)).filter(|chat| chat.state == from) {
            chat.state = to;
            self.agentic_state.dirty = true;
        }
    }

    /// Notes in each chat whether a question of it is open. That can also be so where no turn runs, as a program may call a tool after
    /// its last answer.
    fn agent_tools_mark(&mut self) {
        for chat in &mut self.agentic_state.fleet.chats {
            let asks = self.agent_tools.asked.iter().any(|asked| asked.by == Some(chat.id));
            if chat.asks != asks {
                chat.asks = asks;
                self.agentic_state.dirty = true;
            }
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::shortcut_tests::{app, with_a_file};

    #[test]
    fn a_line_that_leaves_the_computer_only_runs_once_and_enter_on_its_card_says_no() {
        let (mut window, folder) = with_a_file("asks-for-a-push");
        let hex = app(&mut window);
        assert!(hex.tools_handle_command("debug.trust_workspace_and_run") && hex.tools.is_workspace_trusted());
        hex.shell_clear_cards_test();
        hex.agentic_state.looked = true;
        let chat = hex.agentic_state.fleet.new_chat(ProviderKind::ClaudeCode, 1);
        let agent = hex.agentic_state.fleet.new_helper(chat, Some("a1".to_owned()), "A test for the gate", "Write a test", 1).expect("an agent");
        let labels = |hex: &mut HexApp, line: &str| -> Vec<String> {
            hex.agent_tools_ask_for(chat, agent, Question { number: 1, says: format!("wants to run `{line}`"), about: About::Command(line.to_owned()) });
            let asks = hex.agent_tools_asks(chat).pop().expect("it asks");
            hex.agent_tools_answer(asks.id, None);
            asks.answers.into_iter().map(|(label, _)| label).collect()
        };
        assert_eq!(labels(hex, "hidl test scripts/Tests.hor && git push"), ["Run It Once", "No"]);
        assert_eq!(labels(hex, "hidl test scripts/Tests.hor"), ["Run It Once", "Always Run hidl test Here", "No"]);
        assert_eq!(labels(hex, "cargo fmt && cargo test"), ["Run It Once", "Always Run cargo fmt and cargo test Here", "No"]);
        hex.shell_clear_cards_test();

        // The keys go to its card with one stroke, and the next one is the careful answer.
        let (reply, said) = std::sync::mpsc::channel();
        hex.agent_tools_ask(Some(agent), 0, ["run the tests", ""], Some("the tests"), reply);
        let labels: Vec<String> = hex.agent_tools_asks(chat)[0].answers.iter().map(|(label, _)| label.clone()).collect();
        assert_eq!(labels, ["Allow", "Allow the Tests for This Agent", "No"]);
        window.frame();
        assert_eq!(app(&mut window).shell_open_cards_test(), [["Allow", "Show Chat", "No"]]);
        app(&mut window).dispatch(AppAction::RunCommand("notifications.accept".to_owned()));
        window.frame();
        assert!(said.try_recv().is_err(), "one stroke is no answer");
        window.key(horizon_input::Key::Enter, None);
        window.frame();
        assert_eq!(said.try_recv(), Ok(Said::No));
        assert!(app(&mut window).agent_tools_asks(chat).is_empty());
        drop(window);
        let _ = std::fs::remove_dir_all(folder);
    }

    /// Nobody would look for an open question among the chats that are over.
    #[test]
    fn a_chat_with_an_open_question_needs_input_also_when_no_turn_runs() {
        use crate::agentic::rows::{Dot, Part, dot};
        let mut hex = HexApp::new(crate::app::LaunchOptions::default());
        hex.agentic_state.looked = true;
        let chat = hex.agentic_state.fleet.new_chat(ProviderKind::ClaudeCode, 1);
        let agent = hex.agentic_state.fleet.new_helper(chat, None, "A test for the gate", "Write a test", 1).expect("an agent");
        let stands = |hex: &HexApp| {
            let families = hex.agentic_state.fleet.families();
            let whole = families.whole(chat).expect("the chat");
            (Part::of(&whole, 1), dot(&whole))
        };
        for state in [ChatState::Idle, ChatState::Done, ChatState::Stopped, ChatState::Failed] {
            for id in [chat, agent] {
                hex.agentic_state.fleet.chat_mut(id).expect("it").state = state;
            }
            let before = stands(&hex);
            for by in [chat, agent] {
                let (reply, _said) = std::sync::mpsc::channel();
                let number = hex.agent_tools_ask(Some(by), 0, ["run the tests", ""], None, reply);
                assert_eq!(stands(&hex), (Part::NeedsYou, Dot::Needs), "{state:?}");
                let [row, _, card] = hex.agentic_says_test(by);
                assert!(row.contains("wants to run the tests") && card.contains("wants to run the tests"), "{state:?}: {row}, {card}");
                hex.agent_tools_answer(number, None);
                assert_eq!((stands(&hex), hex.agentic_state.fleet.chat(by).expect("it").state), (before, state));
            }
        }
    }

    /// Whoever reads the row and presses the button on the card has to allow what the row says. So both show the oldest question, and
    /// a newer one never takes the place of the one that is about to be answered.
    #[test]
    fn the_row_the_tab_and_the_card_show_the_oldest_question() {
        let (mut window, folder) = with_a_file("asks-twice");
        let hex = app(&mut window);
        hex.shell_clear_cards_test();
        hex.agentic_state.looked = true;
        let chat = hex.agentic_state.fleet.new_chat(ProviderKind::ClaudeCode, 1);
        let agent = hex.agentic_state.fleet.new_helper(chat, Some("a1".to_owned()), "A test for the gate", "Write a test", 1).expect("an agent");
        for id in [chat, agent] {
            hex.agentic_state.fleet.chat_mut(id).expect("it").state = ChatState::Working;
        }
        let mut waits = Vec::new();
        // More than there is room for cards.
        let wants: Vec<String> = (1..=7).map(|number| format!("run step {number}")).collect();
        for want in &wants {
            let (reply, said) = std::sync::mpsc::channel();
            hex.agent_tools_ask(Some(agent), 0, [want, ""], None, reply);
            waits.push(said);
        }
        for (at, want) in wants.iter().enumerate() {
            window.comes_to_rest();
            let hex = app(&mut window);
            let seen = hex.shell_asks().expect("a card");
            let [row, more, tab] = hex.agentic_says_test(agent);
            assert!(seen.contains(want.as_str()) && row.contains(want.as_str()) && tab.contains(want.as_str()), "{want}: {seen}, {row}, {tab}");
            let behind = wants.len() - at - 1;
            assert_eq!(more.ends_with(" more"), behind > 0, "{more}");
            assert!(behind == 0 || more == format!("{behind} more"), "{more}");
            // Nobody has answered one that waits.
            assert!(waits[at..].iter().all(|said| said.try_recv().is_err()));
            hex.shell_press_card(Some(if at % 2 == 0 { "Allow" } else { "No" }));
            window.comes_to_rest();
            assert_eq!(waits[at].try_recv(), Ok(if at % 2 == 0 { Said::Yes } else { Said::No }), "{want}");
        }
        assert_eq!(app(&mut window).shell_asks(), None);
        drop(window);
        let _ = std::fs::remove_dir_all(folder);
    }
}
