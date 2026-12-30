//! What the Agentic workspace keeps: providers, chats, what a chat said and did, the files it changed and its plan. Plain data,
//! no UI and no processes, so it is tested on its own.

use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use regex::RegexBuilder;

use super::family::{Families, Helper, Lack};
use super::steps::Step;
use super::{changed, rows};

/// The agent systems Hex can talk to, in the order the sidebar lists them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ProviderKind {
    /// A llama.cpp server on this machine (`LO`).
    Local,
    Antigravity,
    ClaudeCode,
    Codex,
}

impl ProviderKind {
    pub const ALL: [Self; 4] = [
        Self::Local,
        Self::Antigravity,
        Self::ClaudeCode,
        Self::Codex,
    ];

    /// The two letters in the badge.
    pub const fn code(self) -> &'static str {
        match self {
            Self::Local => "LO",
            Self::Antigravity => "AN",
            Self::ClaudeCode => "CC",
            Self::Codex => "CO",
        }
    }

    /// The name in the fleet's provider rows.
    pub const fn title(self) -> &'static str {
        match self {
            Self::Local => "Local",
            Self::Antigravity => "Antigravity",
            Self::ClaudeCode => "Claude Code",
            Self::Codex => "Codex",
        }
    }

    /// The name with what is behind it, for the picker.
    pub const fn long_title(self) -> &'static str {
        match self {
            Self::Local => "Local (Llama.cpp)",
            other => other.title(),
        }
    }

    /// The programs looked for on PATH, first found wins. Local runs `llama-server` itself.
    pub const fn programs(self) -> &'static [&'static str] {
        match self {
            Self::Local => &["llama-server"],
            Self::Antigravity => &["agy", "antigravity"],
            Self::ClaudeCode => &["claude"],
            Self::Codex => &["codex"],
        }
    }

    /// Who makes the program, and the page that says how to get it. Hex installs none of them.
    pub const fn maker(self) -> Option<(&'static str, &'static str)> {
        match self {
            Self::Local => None,
            Self::Antigravity => Some(("Google", "https://antigravity.google/docs/install/?tab=cli")),
            Self::ClaudeCode => Some(("Anthropic", "https://code.claude.com/docs/en/setup")),
            Self::Codex => Some(("OpenAI", "https://learn.chatgpt.com/docs/codex/cli")),
        }
    }

    /// What is said when the program isn't there.
    pub fn not_installed(self) -> String {
        match self.maker() {
            Some((maker, page)) => format!("{} isn't installed or not on PATH. Get it from {maker}: {page}", self.title()),
            None => "llama-server isn't installed or not on PATH. Set Up llama.cpp installs it.".to_owned(),
        }
    }

    /// What is said when nobody is signed in there. The person does that in the program itself, Hex has no sign-in for it.
    pub fn not_signed_in(self) -> String {
        if self == Self::Local {
            return "The local model requires no sign-in".to_owned();
        }
        let (title, program) = (self.title(), self.programs()[0]);
        if self == Self::Antigravity {
            // It gives the same answer when it can't ask its service whether the sign-in still counts.
            return format!("{title}: no account signed in, or no network. If the network works, run {program} in a terminal, sign in, then send the message again.");
        }
        format!("Not signed in to {title}. Run {program} in a terminal, sign in, then send the message again.")
    }

    pub fn id(self) -> &'static str {
        match self {
            Self::Local => "local",
            Self::Antigravity => "antigravity",
            Self::ClaudeCode => "claude_code",
            Self::Codex => "codex",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|k| k.id().eq_ignore_ascii_case(id))
    }
}

/// Whether a provider's program is there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProviderStatus {
    /// Being looked for.
    Checking,
    Ready,
    /// Not installed (or not set up), and what to do about it.
    Missing(String),
}

impl ProviderStatus {
    pub fn is_ready(&self) -> bool {
        matches!(self, Self::Ready)
    }

    /// The word in the row: `Ready`, `Checking`, `Not installed`.
    pub fn word(&self) -> &'static str {
        match self {
            Self::Checking => "Checking",
            Self::Ready => "Ready",
            Self::Missing(_) => "Not installed",
        }
    }
}

/// One provider as discovered on this machine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderInfo {
    pub kind: ProviderKind,
    pub version: Option<String>,
    pub status: ProviderStatus,
    pub program: Option<PathBuf>,
}

impl ProviderInfo {
    pub fn checking(kind: ProviderKind) -> Self {
        Self {
            kind,
            version: None,
            status: ProviderStatus::Checking,
            program: None,
        }
    }

    /// `Claude Code 2.1.353`, as the row says it.
    pub fn row_title(&self) -> String {
        match &self.version {
            Some(v) => format!("{} {v}", self.kind.title()),
            None => self.kind.title().to_owned(),
        }
    }
}

/// What the agent may do without asking (`--permission-mode`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum PermissionMode {
    /// Ask each time (C# `Default`, shown as `Auto` in the composer's pill when nothing is set).
    #[default]
    Auto,
    AcceptEdits,
    /// Another model of the same maker looks at what the agent wants to do, and the person is asked only where that one says so.
    Judged,
    Plan,
    Bypass,
}

impl PermissionMode {
    pub const ALL: [Self; 5] = [Self::Auto, Self::AcceptEdits, Self::Judged, Self::Plan, Self::Bypass];

    /// Whether an agent of this kind knows the mode.
    pub const fn is_for(self, provider: ProviderKind) -> bool {
        !matches!(self, Self::Judged) || matches!(provider, ProviderKind::ClaudeCode | ProviderKind::Codex)
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Auto => "Ask First",
            Self::AcceptEdits => "Ask Before Commands",
            Self::Judged => "Approval by Model",
            Self::Plan => "Plan Only",
            Self::Bypass => "Never Ask",
        }
    }

    /// What that means, behind the label.
    pub const fn says(self) -> &'static str {
        match self {
            Self::Auto => "before every change and every command",
            Self::AcceptEdits => "files are changed without asking",
            Self::Judged => "a model approves commands for you, it can be wrong",
            Self::Plan => "read-only, creates a plan",
            Self::Bypass => "changes files and runs any command without asking",
        }
    }

    pub fn next(self) -> Self {
        let at = Self::ALL.iter().position(|m| *m == self).unwrap_or(0);
        Self::ALL[(at + 1) % Self::ALL.len()]
    }
}

/// The tabs of the column at the right of a chat.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Side {
    #[default]
    Changes,
    Plan,
    Agents,
}

impl Side {
    pub const ALL: [Self; 3] = [Self::Changes, Self::Plan, Self::Agents];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Changes => "Changes",
            Self::Plan => "Plan",
            Self::Agents => "Agents",
        }
    }

    pub const fn command(self) -> &'static str {
        match self {
            Self::Changes => "agentic.changes",
            Self::Plan => "agentic.plan",
            Self::Agents => "agentic.agents",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Role {
    User,
    Agent,
    /// A line of Hex's own (the agent started, stopped, was not found).
    Notice,
    /// A tool the agent used, one row.
    Tool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Message {
    pub role: Role,
    pub text: String,
    pub error: bool,
    pub at_ms: u64,
    /// The call of a tool of Hex that this row is about.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step: Option<Step>,
    /// The chat of the agent that was started here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<u64>,
    /// The chat that has said it, where it wasn't the person.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<u64>,
}

impl Message {
    pub fn new(role: Role, text: impl Into<String>, at_ms: u64) -> Self {
        Self {
            role,
            text: text.into(),
            error: false,
            at_ms,
            step: None,
            agent: None,
            from: None,
        }
    }

    /// A row for a call of a tool of Hex.
    pub fn of_step(step: Step, at_ms: u64) -> Self {
        Self { step: Some(step.clone()), ..Self::new(Role::Tool, step.line(), at_ms) }
    }

    /// The row where an agent was started, by its name.
    pub fn of_agent(agent: u64, name: &str, at_ms: u64) -> Self {
        Self { agent: Some(agent), ..Self::new(Role::Tool, format!("Agent {name}"), at_ms) }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ChatState {
    Idle,
    Working,
    /// Asked the person something or wants permission.
    Waiting,
    Failed,
    Stopped,
    Done,
}

/// A file an agent changed, with what it changed it from and to (one entry per edit).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileChange {
    pub path: String,
    pub tool: String,
    pub old: String,
    pub new: String,
    /// The line of the file at which both begin, counted from 1, where it is known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<u32>,
    /// The turn of the chat that made it, once it is over and kept.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn: Option<u32>,
    /// The agent that made it, if that one runs in the program of the chat, which keeps the changes of all in there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<u64>,
    /// Who was at work at the same time and may have written it as well, because a command did it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub others: Vec<u64>,
    /// The number of the call that made it, as long as it isn't certain who called.
    #[serde(skip)]
    pub call: u64,
}

/// How an entity differs from before.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum How {
    /// It doesn't, but something in it does.
    Same,
    New,
    Changed,
    Gone,
}

/// An entity of a scene or prefab that a chat has changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntityChange {
    pub name: String,
    /// How many others it is in.
    pub depth: usize,
    pub how: How,
    /// What it is made of or what of it has changed.
    pub says: String,
    /// Where it begins in the file, counted from 0, if it is still there.
    pub line: Option<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PlanState {
    Pending,
    Active,
    Done,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanItem {
    pub text: String,
    pub state: PlanState,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Chat {
    pub id: u64,
    pub title: String,
    pub provider: ProviderKind,
    pub model: String,
    /// How much it is to think, in the word of its program. Empty leaves it to that.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub effort: String,
    /// The model that answered last, as the program calls it.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub uses: String,
    pub mode: PermissionMode,
    /// The chat that this one is a copy of.
    pub parent: Option<u64>,
    /// For whom it works, if an agent has started it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub helper: Option<Helper>,
    /// What an agent lacks that has its task and hasn't begun. It counts as one at work, because nobody has to do anything for it.
    #[serde(skip)]
    pub lacks: Option<Lack>,
    /// A question of it is open, whether a turn runs or not.
    #[serde(skip)]
    pub asks: bool,
    pub messages: Vec<Message>,
    pub state: ChatState,
    pub unread: u32,
    pub cost: f64,
    /// What it has taken in this run of Hex, in tokens. What was read again from the maker's cache isn't in it.
    #[serde(skip)]
    pub tokens: u64,
    /// What was read again from there.
    #[serde(skip)]
    pub read_again: u64,
    /// When what the person said last was on its way to the program.
    #[serde(skip)]
    pub heard_ms: Option<u64>,
    /// How many tokens the conversation has, and how many fit. 0 where it isn't known.
    #[serde(skip)]
    pub context: [u64; 2],
    pub started_ms: u64,
    /// How long its turns took, without the one that runs.
    #[serde(default)]
    pub worked_ms: u64,
    /// When the turn began that runs.
    #[serde(skip)]
    pub turn_began_ms: Option<u64>,
    /// The files that were accepted, and how many lines were put in and taken out of them.
    #[serde(default)]
    pub accepted: [usize; 3],
    pub changes: Vec<FileChange>,
    pub plan: Vec<PlanItem>,
    /// What the person has written for the time after this turn.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub queued: Vec<String>,
    /// The agent program's own id of this conversation, to carry on with it next turn.
    pub session: Option<String>,
}

impl Chat {
    /// Counts changes that the person wants to keep.
    fn accepts(&mut self, taken: &[&FileChange]) {
        for (known, new) in self.accepted.iter_mut().zip(changed::count(taken.iter().copied())) {
            *known += new;
        }
    }

    /// The turn that ran is over.
    pub fn turn_ends(&mut self, now_ms: u64) {
        if let Some(began) = self.turn_began_ms.take() {
            self.worked_ms += now_ms.saturating_sub(began);
        }
    }

    pub fn is_running(&self) -> bool {
        matches!(self.state, ChatState::Working | ChatState::Waiting)
    }
}

/// All the chats of this Hex.
#[derive(Debug, Default)]
pub struct Fleet {
    pub chats: Vec<Chat>,
    pub selected: Option<u64>,
    pub filter: String,
    next_id: u64,
}

impl Fleet {
    pub fn new_chat(&mut self, provider: ProviderKind, now_ms: u64) -> u64 {
        // Another Hex makes chats for the same file, so counting on isn't enough. `now_ms` begins with this one.
        let clock = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |since| since.as_millis() as u64);
        self.next_id = (self.next_id + 1).max(clock * 1024 + u64::from(std::process::id() % 1024));
        let id = self.next_id;
        self.chats.push(Chat {
            id,
            title: String::new(),
            provider,
            model: String::new(),
            effort: String::new(),
            uses: String::new(),
            mode: PermissionMode::Auto,
            parent: None,
            helper: None,
            lacks: None,
            asks: false,
            messages: Vec::new(),
            state: ChatState::Idle,
            unread: 0,
            cost: 0.0,
            tokens: 0,
            read_again: 0,
            heard_ms: None,
            context: [0; 2],
            started_ms: now_ms,
            worked_ms: 0,
            turn_began_ms: None,
            accepted: [0; 3],
            changes: Vec::new(),
            plan: Vec::new(),
            queued: Vec::new(),
            session: None,
        });
        self.selected = Some(id);
        id
    }

    pub fn chat(&self, id: u64) -> Option<&Chat> {
        self.chats.iter().find(|c| c.id == id)
    }

    pub fn chat_mut(&mut self, id: u64) -> Option<&mut Chat> {
        self.chats.iter_mut().find(|c| c.id == id)
    }

    pub fn selected_chat(&self) -> Option<&Chat> {
        self.selected.and_then(|id| self.chat(id))
    }

    /// The chats in which what is searched for was said or stands in the title, in the order of the list: those that need the
    /// person, those at work, and then the others with the last one first. The agents of a chat stand below it and count for
    /// where it is, and one of them that is found brings those above it along.
    pub fn visible(&self) -> Vec<&Chat> {
        let wanted = RegexBuilder::new(&regex::escape(self.filter.trim())).case_insensitive(true).build();
        let is_wanted = |chat: &Chat| {
            let has = |text: &str| wanted.as_ref().is_ok_and(|wanted| wanted.is_match(text));
            has(&chat.title) || has(chat.provider.title()) || chat.messages.iter().any(|message| has(&message.text))
        };
        let families = self.families();
        let rank = |chat: &Chat| match chat.state {
            ChatState::Waiting => 0,
            ChatState::Working => 1,
            _ => 2,
        };
        let mut shown = Vec::new();
        for chat in self.chats.iter().filter(|chat| !chat.is_helper()) {
            let mut all = families.agents(chat.id);
            all.insert(0, chat);
            let place = (all.iter().map(|chat| rank(chat)).min(), std::cmp::Reverse(all.iter().map(|chat| rows::last_ms(chat)).max()));
            if !self.filter.trim().is_empty() {
                let mut above: HashSet<u64> = HashSet::new();
                // Those above stand before it, so they are asked last.
                for at in (0..all.len()).rev() {
                    if above.contains(&all[at].id) || is_wanted(all[at]) {
                        above.extend([Some(all[at].id), all[at].helper.as_ref().map(|helper| helper.of)].into_iter().flatten());
                    }
                }
                all.retain(|chat| above.contains(&chat.id));
            }
            if !all.is_empty() {
                shown.push((place, all));
            }
        }
        shown.sort_by_key(|(place, _)| *place);
        shown.into_iter().flat_map(|(_, all)| all).collect()
    }

    /// The chat `step` places along the list as it is shown, wrapping. Agents are left out, from one of them it goes on at its chat.
    pub fn step(&self, step: isize) -> Option<u64> {
        let mut shown = self.visible();
        shown.retain(|chat| !chat.is_helper());
        let selected = self.selected.map(|id| self.top(id));
        if shown.is_empty() {
            return None;
        }
        let at = shown
            .iter()
            .position(|c| Some(c.id) == selected)
            .map_or(if step >= 0 { -1 } else { 0 }, |i| i as isize);
        let len = shown.len() as isize;
        Some(shown[(at + step).rem_euclid(len) as usize].id)
    }

    /// The first chat that needs the person (Ctrl+Alt+.), after the selected one.
    pub fn next_needing_me(&self) -> Option<u64> {
        let shown = self.visible();
        let from = shown
            .iter()
            .position(|c| Some(c.id) == self.selected)
            .map_or(0, |i| i + 1);
        (0..shown.len())
            .map(|k| shown[(from + k) % shown.len()])
            .find(|c| c.state == ChatState::Waiting || c.unread > 0)
            .map(|c| c.id)
    }

    /// Takes the changes of `id` and its agents to a file out of the list, because the person wants to keep them.
    pub fn accept(&mut self, id: u64, path: &str) {
        for (owner, taken) in self.take_changes(id, path) {
            let whose: HashSet<u64> = taken.iter().filter_map(|change| change.by).chain([owner]).collect();
            for whose in whose {
                let its: Vec<&FileChange> = taken.iter().filter(|change| whose == owner || change.by == Some(whose)).collect();
                if let Some(chat) = self.chat_mut(whose) {
                    chat.accepts(&its);
                }
            }
        }
    }

    /// Takes the changes of `id` and its agents to a file out of the list, each with the chat that has kept it.
    pub fn take_changes(&mut self, id: u64, path: &str) -> Vec<(u64, Vec<FileChange>)> {
        let families = self.families();
        let Some(whole) = families.whole(id) else { return Vec::new() };
        let who: HashSet<u64> = whole.ids().collect();
        let owners: HashSet<u64> = whole.changes.iter().map(|(owner, _)| *owner).collect();
        let mut taken = Vec::new();
        for owner in owners {
            let Some(chat) = self.chat_mut(owner) else { continue };
            let is_it = |change: &FileChange| change.path == path && (who.contains(&owner) || change.by.is_some_and(|by| who.contains(&by)));
            let (its, stay) = std::mem::take(&mut chat.changes).into_iter().partition(is_it);
            chat.changes = stay;
            taken.push((owner, its));
        }
        taken.retain(|(_, its)| !its.is_empty());
        taken
    }

    /// Takes a chat out with everybody who works for it.
    pub fn remove(&mut self, id: u64) {
        let above = self.chat(id).and_then(|chat| chat.helper.as_ref()).map(|helper| helper.of);
        let agents = self.agents_of(id);
        self.chats.retain(|chat| chat.id != id && !agents.contains(&chat.id));
        if self.selected.is_some_and(|shown| self.chat(shown).is_none()) {
            let last = || self.chats.iter().rev().find(|chat| !chat.is_helper()).map(|chat| chat.id);
            self.selected = above.or_else(last);
        }
    }

    /// Replaces the fleet's chats with ones loaded from disk, ensuring ids stay unique and any
    /// interrupted chat resumes as `Stopped`.
    pub fn restore(&mut self, mut chats: Vec<Chat>, selected: Option<u64>) {
        // An agent whose chat is gone would never be in the list.
        let families = Families::of(&chats);
        let known: HashSet<u64> = chats.iter().filter(|chat| !chat.is_helper()).flat_map(|chat| std::iter::once(chat.id).chain(families.agents(chat.id).into_iter().map(|agent| agent.id))).collect();
        chats.retain(|chat| known.contains(&chat.id));
        let mut max_id = 0u64;
        for chat in &mut chats {
            if chat.id > max_id {
                max_id = chat.id;
            }
            // Nobody waits for an answer any more either.
            if chat.is_running() {
                chat.state = ChatState::Stopped;
                let last = chat.messages.last().map_or(chat.started_ms, |message| message.at_ms);
                chat.messages.push(Message::new(Role::Notice, "Hex was closed during this turn. The turn was stopped.", last));
            }
            // The number of a chat has the time in it at which it was made.
            if chat.started_ms < rows::FIRST_MS {
                chat.started_ms = chat.id / 1024;
            }
        }
        self.next_id = max_id;
        self.selected = selected
            .filter(|id| chats.iter().any(|c| c.id == *id))
            .or_else(|| chats.iter().rev().find(|chat| !chat.is_helper()).map(|chat| chat.id));
        self.chats = chats;
    }
}

/// The title of a chat from what was first asked: one line, short.
pub fn title_from(prompt: &str) -> String {
    let line = prompt
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("New chat");
    let mut title: String = line.chars().take(48).collect();
    if line.chars().count() > 48 {
        title.push('…');
    }
    title
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stepping_wraps_and_waiting_chats_come_first() {
        let mut fleet = Fleet::default();
        let a = fleet.new_chat(ProviderKind::Codex, 1);
        let b = fleet.new_chat(ProviderKind::ClaudeCode, 2);
        let c = fleet.new_chat(ProviderKind::Local, 3);
        fleet.chat_mut(a).unwrap().state = ChatState::Waiting;
        let order: Vec<u64> = fleet.visible().iter().map(|c| c.id).collect();
        assert_eq!(order, vec![a, c, b]);
        fleet.selected = Some(b);
        assert_eq!(fleet.step(1), Some(a));
        assert_eq!(fleet.step(-1), Some(c));
        assert_eq!(fleet.next_needing_me(), Some(a));
    }

    /// That another model decides for the person is only ever chosen by the person.
    #[test]
    fn a_new_chat_asks_the_person() {
        let mut fleet = Fleet::default();
        for provider in [ProviderKind::ClaudeCode, ProviderKind::Codex, ProviderKind::Antigravity, ProviderKind::Local] {
            let id = fleet.new_chat(provider, 1);
            assert_eq!(fleet.chat(id).map(|chat| chat.mode), Some(PermissionMode::Auto));
            fleet.chat_mut(id).expect("it").mode = PermissionMode::Judged;
        }
        assert_eq!(PermissionMode::default(), PermissionMode::Auto);
        assert!(PermissionMode::Judged.says().contains("it can be wrong"));
    }

    /// What a chat gained since it was saved is missing in the file, and it still opens.
    #[test]
    fn a_chat_that_an_earlier_hex_saved_still_opens() {
        let kept = r#"{"id":7,"title":"The gate","provider":"Codex","model":"","mode":"Auto","parent":null,
            "messages":[{"role":"Tool","text":"Read a.rs","error":false,"at_ms":5}],"state":"Done","unread":0,"cost":0.5,
            "started_ms":1,"changes":[],"plan":[],"session":"s","session_mode":"Plan"}"#;
        let mut chat: Chat = serde_json::from_str(kept).expect("a chat");
        assert_eq!((chat.messages[0].text.as_str(), chat.session.as_deref(), chat.tokens), ("Read a.rs", Some("s"), 0));

        let step = Step::begins(3, "outline", &serde_json::Map::new());
        chat.messages.push(Message::of_step(step, 6));
        chat.tokens = 900;
        let again: Chat = serde_json::from_str(&serde_json::to_string(&chat).expect("JSON")).expect("a chat");
        let row = again.messages[1].step.as_ref().expect("the call");
        assert_eq!((row.says.as_str(), row.runs, again.tokens), ("Reading the outline of the project", false, 0));
    }

    #[test]
    fn what_is_accepted_leaves_the_list_and_is_counted() {
        let mut fleet = Fleet::default();
        let id = fleet.new_chat(ProviderKind::Codex, 1);
        let inside = fleet.new_helper(id, Some("a1".into()), "Inside", "Do it.", 2).unwrap();
        let own = fleet.new_helper(id, None, "With a program of its own", "Do it.", 3).unwrap();
        let change = |path: &str, old: &str, new: &str| FileChange { path: path.into(), tool: "Edit".into(), old: old.into(), new: new.into(), ..FileChange::default() };
        let chat = fleet.chat_mut(id).unwrap();
        chat.changes = vec![change("a.hor", "one", "two\nthree"), change("b.hor", "", "new"), FileChange { by: Some(inside), ..change("a.hor", "x", "y") }];
        fleet.chat_mut(own).unwrap().changes.push(change("c.hor", "", "more"));
        let left = |fleet: &Fleet| [id, inside, own].map(|id| (fleet.families().whole(id).unwrap().paths().len(), fleet.chat(id).unwrap().accepted));
        assert_eq!(left(&fleet), [(3, [0; 3]), (1, [0; 3]), (1, [0; 3])]);

        // What the person keeps of an agent is kept in its chat as well, and only that.
        fleet.accept(inside, "a.hor");
        assert_eq!(left(&fleet), [(3, [1, 1, 1]), (0, [1, 1, 1]), (1, [0; 3])]);
        fleet.accept(id, "a.hor");
        fleet.accept(id, "c.hor");
        assert_eq!(left(&fleet), [(1, [2, 3, 2]), (0, [1, 1, 1]), (0, [1, 1, 0])]);
        fleet.accept(id, "b.hor");
        assert_eq!(left(&fleet)[0], (0, [3, 4, 2]));
    }

    #[test]
    fn titles_are_one_short_line() {
        assert_eq!(
            title_from("\n  Map this workspace\nmore"),
            "Map this workspace"
        );
        assert!(title_from(&"x".repeat(100)).ends_with('…'));
    }

    #[test]
    fn the_filter_matches_title_or_provider() {
        let mut fleet = Fleet::default();
        let id = fleet.new_chat(ProviderKind::Codex, 1);
        fleet.chat_mut(id).unwrap().title = "Fix the build".into();
        fleet.filter = "build".into();
        assert_eq!(fleet.visible().len(), 1);
        fleet.filter = "claude".into();
        assert!(fleet.visible().is_empty());
        fleet.chat_mut(id).unwrap().messages.push(Message::new(Role::Agent, "The gate (left) opens.", 1));
        fleet.filter = "GATE (".into();
        assert_eq!(fleet.visible().len(), 1, "what was said counts too, and nothing in it is a pattern");
    }
}
