//! Chats for a program that uses Hex as a person does, such as `examples/drive.rs`: it begins one, says something, answers questions
//! by a rule that was written down before, and reads afterwards what came of it.

mod inside;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use horizon_agent::answer::short;
use serde_json::{Value, json};

use super::*;
use crate::agentic::looks;
use crate::app::HexApp;

/// What a question of an agent is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// A tool of Hex.
    Tool,
    /// Changes to files of the project.
    Files,
    Command,
    /// It has a plan and wants to begin.
    Plan,
    /// It wants to know something.
    Choice,
    Other,
}

/// A question that waits for the person.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asks {
    pub number: u64,
    pub chat: Option<u64>,
    pub kind: Kind,
    pub says: String,
    /// The command, or what it would run in the game.
    pub code: String,
    /// The buttons below it. The first is the shortest yes.
    pub answers: Vec<String>,
    /// The last button is a no.
    pub has_no: bool,
}

/// What is said to questions while nobody is there. Whatever it doesn't name is a no.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Rule {
    folder: PathBuf,
    tools: bool,
    files: bool,
    looks: bool,
    plan: bool,
    choice: bool,
    commands: Vec<String>,
    /// Every command that stays in the folder of the project by its words.
    inside: bool,
    /// A yes holds for the rest of the chat where there is one that does.
    keeps: bool,
}

/// The folder of this program, where the player and `hidl` stand beside it.
fn tools() -> Option<PathBuf> {
    std::env::current_exe().ok()?.parent().map(Path::to_path_buf)
}

impl Rule {
    /// Reads `tools files looks plan choice keeps commands=cargo,npm`, for the project in `folder`. `commands=inside` is for copies of
    /// projects: a yes to every command that doesn't lead out of the copy.
    pub fn read(words: &str, folder: &Path) -> Result<Self, String> {
        let mut rule = Self { folder: folder.to_path_buf(), ..Self::default() };
        for word in words.split_whitespace() {
            match word {
                "nothing" => {}
                "tools" => rule.tools = true,
                "files" => rule.files = true,
                "looks" => rule.looks = true,
                "plan" => rule.plan = true,
                "choice" => rule.choice = true,
                "keeps" => rule.keeps = true,
                "commands=inside" => rule.inside = true,
                _ => match word.strip_prefix("commands=") {
                    Some(names) => rule.commands = names.split(',').map(str::to_ascii_lowercase).filter(|name| !name.is_empty()).collect(),
                    None => return Err(format!("no rule {word}. There are nothing, tools, files, looks, plan, choice, keeps, commands=cargo,npm and commands=inside")),
                },
            }
        }
        Ok(rule)
    }

    /// Which button is pressed. `None` leaves the question open.
    #[must_use]
    pub fn answer(&self, asks: &Asks) -> Option<usize> {
        let yes = match asks.kind {
            Kind::Tool => self.tools,
            Kind::Files => self.files,
            Kind::Command => self.allows(&asks.code),
            Kind::Plan => self.plan,
            Kind::Choice => self.choice,
            Kind::Other => false,
        };
        match (yes, asks.has_no) {
            // The yes that holds for longer stands between the one for this time and the no.
            (true, _) => Some(usize::from(self.keeps && asks.kind != Kind::Choice && asks.answers.len() > 2)),
            (false, true) => Some(asks.answers.len() - 1),
            (false, false) => None,
        }
    }

    /// What an agent hears whose command isn't answered with a yes, so that it takes another one and doesn't guess at the reason.
    #[must_use]
    pub fn why_not(&self, asks: &Asks) -> Option<String> {
        if asks.kind != Kind::Command || self.allows(&asks.code) {
            return None;
        }
        let part = inside::leads_out(&asks.code, &self.folder, tools().as_deref()).filter(|_| self.inside);
        Some(match part {
            Some(tmp) if tmp.starts_with("/tmp") => format!("Commands may not write or read {tmp} here. Take $TEMP instead."),
            Some(part) => format!("Commands stay in the folder of the project here, and this part doesn't: {part}"),
            None => "Only some commands may run here, and this isn't one of them.".to_owned(),
        })
    }

    /// Whether every part of `command` is allowed and none of it reaches out of the project.
    fn allows(&self, command: &str) -> bool {
        self.inside && inside::leads_out(command, &self.folder, tools().as_deref()).is_none() || looks::is_made_of(command, &self.folder, |name, part| self.looks && looks::reads(name, part) || self.commands.iter().any(|known| known == name))
    }
}

impl HexApp {
    /// Whether Hex has looked for the programs of the agents. It does so when their workspace is shown for the first time, and
    /// this shows it.
    pub fn chat_programs_are_known(&mut self) -> bool {
        self.agentic_set_active(true);
        let providers = &self.agentic_state.providers;
        !providers.is_empty() && providers.iter().all(|provider| provider.status != ProviderStatus::Checking)
    }

    /// Says that the person trusts the folder that is open, as the button in the question does.
    pub fn chat_trusts_folder(&mut self) {
        self.tools_handle_command("tools.trust_workspace");
    }

    /// The programs of agents that are started from now on get no tools of Hex, to see what they do without them.
    pub fn chats_go_without_tools(&mut self) {
        self.agent_tools_take_away();
    }

    /// Begins a chat with `program` (`claude_code`, `codex`, `antigravity`, `local`) and puts it in front. An empty model or effort
    /// leaves it to the program. `mode` is `ask`, `edit`, `plan` or `auto`, where a second model of
    /// the maker looks at what the agent wants to do. The one that asks nothing isn't for programs.
    pub fn chat_begins(&mut self, program: &str, model: &str, effort: &str, mode: &str) -> Result<u64, String> {
        let kind = ProviderKind::from_id(program).ok_or_else(|| format!("no program {program}. There are claude_code, codex, antigravity and local"))?;
        let mode = match mode {
            "ask" => PermissionMode::Auto,
            "edit" => PermissionMode::AcceptEdits,
            "plan" => PermissionMode::Plan,
            "auto" if PermissionMode::Judged.is_for(kind) => PermissionMode::Judged,
            _ => return Err(format!("no mode {mode} for {program}. There are ask, edit and plan, and auto for claude_code and codex")),
        };
        self.agentic_set_active(true);
        if let Some(ProviderStatus::Missing(why)) = self.agentic_state.providers.iter().find(|provider| provider.kind == kind).map(|provider| &provider.status) {
            return Err(why.clone());
        }
        let id = self.agentic_state.fleet.new_chat(kind, clock_ms());
        let chat = self.agentic_state.fleet.chat_mut(id).ok_or("the chat is gone")?;
        (chat.model, chat.mode) = (model.to_owned(), mode);
        effort.clone_into(&mut self.agentic_state.effort);
        self.agentic_state.dirty = true;
        Ok(id)
    }

    /// The chats that Hex has, the oldest first.
    #[must_use]
    pub fn chats(&self) -> Vec<u64> {
        self.agentic_state.fleet.chats.iter().map(|chat| chat.id).collect()
    }

    pub fn chat_in_front(&mut self, id: u64) {
        self.agentic_show_chat(id);
    }

    /// Says something in the chat that is in front, also while its agent works.
    pub fn chat_hears(&mut self, text: &str) {
        self.agentic_ask(text.trim().to_owned());
    }

    /// Whether an agent is at work in the chat, or waits for an answer.
    #[must_use]
    pub fn chat_runs(&self, id: u64) -> bool {
        self.agentic_state.turns.contains_key(&id) || self.agentic_is_settling(id) || self.agentic_state.fleet.chat(id).is_some_and(Chat::is_running)
    }

    /// How many messages and steps the chat has.
    #[must_use]
    pub fn chat_counts(&self, id: u64) -> [usize; 2] {
        let count = |chat: &Chat| [Role::Agent, Role::Tool].map(|role| chat.messages.iter().filter(|message| message.role == role).count());
        self.agentic_state.fleet.chat(id).map_or([0; 2], count)
    }

    /// Stops the agent of the chat that is in front.
    pub fn chat_stops(&mut self) {
        self.agentic_stop_selected();
    }

    /// Calls a tool of Hex as the program of the chat in front would, for its answer without a model. The rules of the chat hold, and
    /// the window has to go on until the call is done.
    pub fn chat_calls(&mut self, tool: &str, arguments: serde_json::Map<String, Value>) -> Option<std::thread::JoinHandle<Result<horizon_agent::Answer, String>>> {
        let (id, mode) = self.agentic_state.fleet.selected_chat().map(|chat| (chat.id, chat.mode))?;
        let access = self.agent_tools_access(id, mode)?;
        let (folder, tool) = (self.primary_root()?, tool.to_owned());
        Some(std::thread::spawn(move || horizon_agent::link::call(&access.address, &access.ticket, &folder, &tool, arguments, &horizon_agent::Cancel::default()).map_err(|why| why.to_string())))
    }

    /// Ends the program of the chat in front in the middle of its work, to see what Hex does then. `false` when none runs.
    pub fn chat_program_breaks(&mut self) -> bool {
        let program = self.agentic_state.fleet.selected.and_then(|chat| self.agentic_state.programs.get(&chat));
        program.map(crate::agentic::lasting::Lasting::break_off).is_some()
    }

    /// Takes back what the last turn of the chat in front has changed that isn't taken back yet. Gives what Hex says to it.
    pub fn chat_undoes(&mut self) -> String {
        let last = self.agentic_state.fleet.selected.zip(undo_store()).and_then(|(chat, store)| store.summaries(chat).first().map(|turn| turn.number));
        let Some(last) = last else { return "There is no turn to take back".to_owned() };
        self.agentic_undo(last, None, None);
        self.agentic_end_undo();
        self.status.message.clone()
    }

    /// As [`Self::chat_undoes`] on a disk that is busy until something is sent.
    #[cfg(test)]
    pub(in crate::app) fn chat_undoes_slowly(&mut self) -> std::sync::mpsc::Sender<Vec<crate::editor::Prepared>> {
        let (disk, written) = std::sync::mpsc::channel();
        let chat = self.agentic_state.fleet.selected.expect("a chat");
        let turn = undo_store().and_then(|store| Some(store.summaries(chat).first()?.number)).expect("a turn");
        self.agentic_state.honest.undoing = Some(super::takes_back::Undoing { chat, turn, file: None, hunk: None, written });
        disk
    }

    /// Takes back all that is in the list of changes of the chat in front, as Reject All does. Gives what Hex says to it.
    pub fn chat_rejects_all(&mut self) -> String {
        if let Some(chat) = self.agentic_state.fleet.selected {
            self.agentic_reject(chat, self.agentic_changed_paths());
        }
        self.status.message.clone()
    }

    /// The questions of agents that wait for the person, the oldest first.
    #[must_use]
    pub fn chat_questions(&self) -> Vec<Asks> {
        self.agent_tools_questions()
    }

    /// Presses the button `answer` below a question.
    pub fn chat_answers(&mut self, question: u64, answer: usize) {
        self.dispatch(AppAction::AnswerAgent { question, answer: Some(answer) });
    }

    /// Sends the command back that an agent asks about, with the reason. The agent works on.
    pub fn chat_sends_back(&mut self, question: u64, why: &str) {
        self.agent_tools_send_back(question, why);
    }

    /// What a chat has done, for whoever compares: times in ms since its first message, tokens, cost, each step, and the chat as Hex
    /// keeps it. Tokens are those of this run of Hex.
    #[must_use]
    pub fn chat_report(&self, id: u64) -> Value {
        let Some(chat) = self.agentic_state.fleet.chat(id) else { return Value::Null };
        let provider = self.agentic_state.providers.iter().find(|provider| provider.kind == chat.provider);
        let began = chat.messages.first().map_or(0, |message| message.at_ms);
        let since = |at: u64| at.saturating_sub(began);
        let steps: Vec<(u64, u64)> = chat.messages.iter().filter_map(|message| Some((message.at_ms, message.step.as_ref()?.took_ms))).collect();
        let mut tools: BTreeMap<String, usize> = BTreeMap::new();
        for message in chat.messages.iter().filter(|message| message.role == Role::Tool) {
            let own = || format!("own {}", message.text.split_whitespace().next().unwrap_or("tool"));
            *tools.entry(message.step.as_ref().map_or_else(own, |step| step.tool.clone())).or_default() += 1;
        }
        let rows = chat.messages.iter().map(|message| {
            let step = message.step.as_ref();
            json!({
                "at_ms": since(message.at_ms),
                "who": format!("{:?}", message.role),
                "says": short(message.text.trim(), 200),
                "tool": step.map(|step| &step.tool),
                "took_ms": step.map(|step| step.took_ms),
                "failed": message.error || step.is_some_and(Step::did_not_work),
            })
        });
        let first_after = |at: usize, role: Role| chat.messages[at + 1..].iter().take_while(|message| message.role != Role::User).find(|message| message.role == role).map(|message| since(message.at_ms));
        let said = chat.messages.iter().enumerate().filter(|(_, message)| message.role == Role::User);
        let said: Vec<Value> = said.map(|(at, message)| json!({ "at_ms": since(message.at_ms), "first_word_ms": first_after(at, Role::Agent), "first_step_ms": first_after(at, Role::Tool) })).collect();
        let families = self.agentic_state.fleet.families();
        // The program of a chat counts the agents that run in it.
        let with_agents = |of: fn(&Chat) -> u64| families.agents(id).into_iter().filter(|agent| !agent.is_inside()).chain([chat]).map(of).sum::<u64>();
        let running = chat.turn_began_ms.map_or(0, |began| clock_ms().saturating_sub(began));
        json!({
            "program": chat.provider.id(),
            "version": provider.and_then(|provider| provider.version.clone()),
            "model": chat.model,
            "effort": self.agentic_effort(chat.provider, &chat.model),
            "mode": chat.mode.label(),
            "state": format!("{:?}", chat.state),
            "error": chat.messages.iter().rev().find(|message| message.error).map(|message| &message.text),
            "ms": {
                "worked": chat.worked_ms + running,
                "last_message_on_its_way": chat.heard_ms.map(since),
                "tools_of_hex": together(steps),
            },
            "tokens": { "new": chat.tokens, "read_again": chat.read_again, "context": chat.context[0], "fits": chat.context[1] },
            "cost": chat.cost,
            "with_agents": { "new": with_agents(|chat| chat.tokens), "read_again": with_agents(|chat| chat.read_again), "cost": families.taken(id).1 },
            "steps": tools.values().sum::<usize>(),
            "steps_failed": chat.messages.iter().filter(|message| message.step.as_ref().is_some_and(Step::did_not_work)).count(),
            "tools": tools,
            "said": said,
            "changed": families.changes(id).into_iter().map(|change| change.path.as_str()).collect::<std::collections::BTreeSet<_>>(),
            "rows": rows.collect::<Vec<_>>(),
            "agents": self.agentic_state.fleet.chats.iter().filter(|agent| agent.helper.as_ref().is_some_and(|helper| helper.of == id)).map(|agent| self.chat_report(agent.id)).collect::<Vec<_>>(),
            "chat": chat,
        })
    }
}

/// How long at least one of `steps` ran, each with its start and how long it took.
fn together(mut steps: Vec<(u64, u64)>) -> u64 {
    steps.sort_unstable();
    let (mut sum, mut until) = (0, 0);
    for (at, took) in steps {
        let end = at + took;
        sum += end.saturating_sub(at.max(until));
        until = until.max(end);
    }
    sum
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asks(kind: Kind, code: &str) -> Asks {
        Asks { number: 1, chat: Some(1), kind, says: String::new(), code: code.to_owned(), answers: vec!["Allow".into(), "Allow in This Chat".into(), "No".into()], has_no: true }
    }

    #[test]
    fn a_rule_says_yes_once_to_what_it_names_and_no_to_the_rest() {
        let folder = Path::new(if cfg!(windows) { "D:\\Work\\game" } else { "/work/game" });
        let rule = Rule::read("files looks commands=cargo,npm", folder).expect("a rule");
        assert_eq!([Kind::Files, Kind::Tool, Kind::Plan, Kind::Other].map(|kind| rule.answer(&asks(kind, ""))), [Some(0), Some(2), Some(2), Some(2)]);
        assert_eq!(rule.answer(&Asks { has_no: false, ..asks(Kind::Choice, "") }), None);
        for command in ["ls; cat project.hor", "cargo test --test all 2>&1 | tail -20", "npm test", "bash -lc 'cargo check'"] {
            assert_eq!(rule.answer(&asks(Kind::Command, command)), Some(0), "{command}");
        }
        for command in ["rm -r scripts", "hidl test", "cargo test\ngit push", "cargo test --manifest-path=C:\\a\\Cargo.toml", "npm i https://example.com/a.tgz", "cargo run > a"] {
            assert_eq!(rule.answer(&asks(Kind::Command, command)), Some(2), "{command}");
        }
        let keeps = Rule::read("tools keeps commands=inside", folder).expect("a rule");
        assert_eq!([(Kind::Tool, ""), (Kind::Command, "cat > a <<EOF\nb\nEOF"), (Kind::Command, "cat ../a")].map(|(kind, code)| keeps.answer(&asks(kind, code))), [Some(1), Some(1), Some(2)]);
        let why = |command: &str| keeps.why_not(&asks(Kind::Command, command)).unwrap_or_default();
        assert!(why("cat ../a").ends_with("doesn't: ../a") && why("ls > /tmp/a").contains("$TEMP") && why("ls").is_empty(), "{}", why("cat ../a"));
        assert!(rule.why_not(&asks(Kind::Command, "hidl test")).is_some_and(|why| why.starts_with("Only some")) && rule.why_not(&asks(Kind::Plan, "")).is_none());
        assert!(Rule::read("everything", folder).is_err());
        assert_eq!(Rule::read("nothing", folder).expect("a rule").answer(&asks(Kind::Command, "ls")), Some(2));
    }

    #[test]
    fn steps_that_run_beside_each_other_count_once() {
        assert_eq!(together(vec![(100, 50), (0, 10), (120, 10), (140, 30)]), 80);
    }
}
