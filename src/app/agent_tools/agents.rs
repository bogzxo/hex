//! `agents`: a chat gives parts of its work to agents of their own. Hex runs them, each with a program and a chat of its own.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use horizon_agent::{Cancel, code};
use serde::Deserialize;
use serde_json::Value;

use super::desk::Desk;
use super::host::caller;
use crate::agentic::model::ProviderKind;
use crate::app::agentic::agents::{NoAgent, Wanted};

/// How often a call that waits looks whether somebody is done.
const LOOKS: Duration = Duration::from_millis(400);
/// A program gives up on a call after an hour, so it hears before that who is still at work.
const LONGEST: Duration = Duration::from_secs(50 * 60);
/// So often in a row the window may be too busy to answer, which is a few minutes.
const MOST_BUSY: usize = 6;

const NO_CHAT: &str = "Only a chat in Hex has agents, and this program was started somewhere else.";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
enum What {
    #[default]
    Start,
    Wait,
    Read,
    Send,
    Stop,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Task {
    task: String,
    #[serde(default)]
    name: String,
    program: Option<String>,
    #[serde(default)]
    model: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Asked {
    #[serde(rename = "do", default)]
    what: What,
    #[serde(default)]
    tasks: Vec<Task>,
    #[serde(default)]
    agents: Vec<u64>,
    message: Option<String>,
    wait: Option<bool>,
}

impl Task {
    fn wanted(self) -> Result<Wanted, String> {
        let program = self.program.as_deref().map(str::trim).filter(|name| !name.is_empty());
        let program = program.map(|name| {
            let known = || ProviderKind::ALL.map(ProviderKind::id).join(", ");
            ProviderKind::from_id(name).ok_or_else(|| format!("There is no program {name}. Hex knows {}.", known()))
        });
        Ok(Wanted { task: self.task, name: self.name, program: program.transpose()?, model: self.model })
    }
}

impl Desk {
    pub(super) fn agents(&self, asked: Value, cancel: &Cancel) -> Result<String, String> {
        let asked: Asked = code::arguments(asked)?;
        let chat = self.chat.ok_or_else(|| NO_CHAT.to_owned())?;
        let waits = asked.wait.unwrap_or(true);
        if asked.what == What::Start {
            let tasks = asked.tasks.into_iter().map(Task::wanted).collect::<Result<VecDeque<_>, _>>()?;
            return self.start_agents(chat, tasks, waits, cancel);
        }
        let numbers = asked.agents;
        let agents = self.host.in_window(move |hex| hex.agentic_agents(chat, &numbers))??;
        if agents.is_empty() {
            return Ok("You have started no agent.".to_owned());
        }
        match asked.what {
            What::Start | What::Read => self.answers(agents, true),
            What::Wait => {
                self.wait_for(&agents, agents.len(), cancel)?;
                self.answers(agents, true)
            }
            What::Send => {
                let [id] = agents[..] else { return Err("To which one? Give its number in agents.".to_owned()) };
                let text = asked.message.filter(|text| !text.trim().is_empty()).ok_or("Send what? Give message.")?;
                self.host.in_window(move |hex| hex.agentic_tell_agent(chat, id, &text))??;
                if !waits {
                    return Ok(format!("Agent {id} hears it. Its answer comes when it is done."));
                }
                self.wait_for(&[id], 1, cancel)?;
                self.answers(vec![id], true)
            }
            What::Stop => {
                let these = agents.clone();
                self.host.in_window(move |hex| hex.agentic_stop_agents(&these))?;
                self.wait_for(&agents, agents.len(), cancel)?;
                self.answers(agents, true)
            }
        }
    }

    /// Starts an agent for each task. Those that are too many wait until one of the others is done.
    fn start_agents(&self, chat: u64, mut tasks: VecDeque<Wanted>, waits: bool, cancel: &Cancel) -> Result<String, String> {
        if tasks.is_empty() {
            return Err("Give tasks, one for each agent.".to_owned());
        }
        let who = caller(self.chat);
        let mut started: Vec<u64> = Vec::new();
        let mut wrong: Vec<String> = Vec::new();
        let end = Instant::now() + LONGEST;
        while let Some(wanted) = tasks.pop_front() {
            let again = wanted.clone();
            let done = self.host.in_window(move |hex| {
                let of = hex.agentic_caller(who).unwrap_or(chat);
                hex.agentic_start_agent(of, wanted, true)
            })?;
            match done {
                Ok(id) => started.push(id),
                Err(NoAgent::Because(why)) if !wrong.contains(&why) => wrong.push(why),
                Err(NoAgent::Because(_)) => {}
                Err(NoAgent::Full) => {
                    tasks.push_front(again);
                    let others = self.host.in_window(move |hex| hex.agentic_agents(chat, &[]).map(|all| hex.agentic_agents_at_work(&all)))??;
                    if !waits || others.is_empty() || Instant::now() >= end {
                        let left: Vec<String> = tasks.drain(..).map(|task| if task.name.is_empty() { task.task.chars().take(60).collect() } else { task.name }).collect();
                        wrong.push(format!("As many agents as may be are at work already, so these weren't started: {}. Start them when one is done.", left.join("; ")));
                        break;
                    }
                    self.wait_for(&others, 1, cancel)?;
                }
            }
        }
        if started.is_empty() {
            return Err(wrong.join("\n"));
        }
        if waits {
            self.wait_for(&started, started.len(), cancel)?;
        }
        let mut said = self.answers(started, waits)?;
        if !waits {
            said.push_str("\n\nGo on with your own work. Their answers come to you when they are done, also after your turn, or with do wait.");
        }
        wrong.insert(0, said);
        Ok(wrong.join("\n\n"))
    }

    /// Waits until so `many` of these agents are over.
    fn wait_for(&self, agents: &[u64], many: usize, cancel: &Cancel) -> Result<(), String> {
        let end = Instant::now() + LONGEST;
        let mut busy = 0;
        loop {
            let these = agents.to_vec();
            match self.host.in_window(move |hex| hex.agentic_agents_at_work(&these).len()) {
                Ok(at_work) if agents.len() - at_work >= many => return Ok(()),
                Ok(_) => busy = 0,
                Err(why) if busy == MOST_BUSY => return Err(why),
                Err(_) => busy += 1,
            }
            if cancel.is_stopped() {
                return Err("Stopped.".to_owned());
            }
            if Instant::now() >= end {
                return Ok(());
            }
            std::thread::sleep(LOOKS);
        }
    }

    fn answers(&self, agents: Vec<u64>, whole: bool) -> Result<String, String> {
        let said = self.host.in_window(move |hex| agents.into_iter().map(|id| hex.agentic_agent_says(id, whole)).collect::<Vec<_>>())?;
        Ok(said.join("\n\n"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_program_goes_by_its_name_and_another_one_is_an_error() {
        let asked: Asked = code::arguments(json!({ "tasks": [{ "task": "Look.", "program": "codex" }, { "task": "Look." }] })).expect("it is right");
        assert_eq!((asked.what, asked.wait), (What::Start, None));
        let wanted: Vec<_> = asked.tasks.into_iter().map(|task| task.wanted().expect("it is there").program).collect();
        assert_eq!(wanted, [Some(ProviderKind::Codex), None]);
        let other = Task { task: String::new(), name: String::new(), program: Some("excel".into()), model: String::new() };
        assert_eq!(other.wanted().expect_err("there is none"), "There is no program excel. Hex knows local, antigravity, claude_code, codex.");
        assert!(code::arguments::<Asked>(json!({ "task": "Look." })).is_err());
    }
}
