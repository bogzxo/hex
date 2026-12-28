//! What the Agentic workspace keeps: providers, chats, what a chat said and did, the files it changed and its plan. Plain data,
//! no UI and no processes, so it is tested on its own.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use regex::RegexBuilder;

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
            Some((maker, page)) => format!("{} isn't installed, or isn't on the PATH. It comes from {maker}: {page}", self.title()),
            None => "llama-server isn't installed, or isn't on the PATH. Set Up llama.cpp gets it.".to_owned(),
        }
    }

    /// What is said when nobody is signed in there. The person does that in the program itself, Hex has no sign-in for it.
    pub fn not_signed_in(self) -> String {
        if self == Self::Local {
            return "The local model needs no sign-in.".to_owned();
        }
        format!("{} isn't signed in. Run {} in a terminal and sign in there, then send your message again.", self.title(), self.programs()[0])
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
            Self::Auto => "Asks first",
            Self::AcceptEdits => "Asks before commands",
            Self::Judged => "Asks a second model",
            Self::Plan => "Only plans",
            Self::Bypass => "Asks nothing",
        }
    }

    /// What that means, behind the label.
    pub const fn says(self) -> &'static str {
        match self {
            Self::Auto => "before it changes or runs something",
            Self::AcceptEdits => "changes files by itself",
            Self::Judged => "its maker's own looks at its commands",
            Self::Plan => "reads and makes a plan",
            Self::Bypass => "changes and runs everything",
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
}

impl Message {
    pub fn new(role: Role, text: impl Into<String>, at_ms: u64) -> Self {
        Self {
            role,
            text: text.into(),
            error: false,
            at_ms,
            step: None,
        }
    }

    /// A row for a call of a tool of Hex.
    pub fn of_step(step: Step, at_ms: u64) -> Self {
        Self { step: Some(step.clone()), ..Self::new(Role::Tool, step.line(), at_ms) }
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
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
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
    pub mode: PermissionMode,
    pub parent: Option<u64>,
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
    /// Takes a change out of the list, because the person wants to keep it.
    pub fn accept(&mut self, path: &str) {
        let (taken, stay): (Vec<_>, Vec<_>) = std::mem::take(&mut self.changes).into_iter().partition(|change| change.path == path);
        self.changes = stay;
        for (known, new) in self.accepted.iter_mut().zip(changed::count(&taken)) {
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
            mode: PermissionMode::Auto,
            parent: None,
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
    /// person, those at work, and then the others with the last one first.
    pub fn visible(&self) -> Vec<&Chat> {
        let wanted = RegexBuilder::new(&regex::escape(self.filter.trim())).case_insensitive(true).build();
        let is_wanted = |chat: &Chat| {
            let has = |text: &str| wanted.as_ref().is_ok_and(|wanted| wanted.is_match(text));
            has(&chat.title) || has(chat.provider.title()) || chat.messages.iter().any(|message| has(&message.text))
        };
        let mut shown: Vec<&Chat> = self.chats.iter().filter(|chat| self.filter.trim().is_empty() || is_wanted(chat)).collect();
        let rank = |chat: &Chat| match chat.state {
            ChatState::Waiting => 0,
            ChatState::Working => 1,
            _ => 2,
        };
        shown.sort_by_key(|chat| (rank(chat), std::cmp::Reverse(rows::last_ms(chat))));
        shown
    }

    /// The chat `step` places along the list as it is shown, wrapping.
    pub fn step(&self, step: isize) -> Option<u64> {
        let shown = self.visible();
        if shown.is_empty() {
            return None;
        }
        let at = shown
            .iter()
            .position(|c| Some(c.id) == self.selected)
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

    pub fn remove(&mut self, id: u64) {
        self.chats.retain(|c| c.id != id);
        if self.selected == Some(id) {
            self.selected = self.chats.last().map(|c| c.id);
        }
    }

    /// Replaces the fleet's chats with ones loaded from disk, ensuring ids stay unique and any
    /// interrupted chat resumes as `Stopped`.
    pub fn restore(&mut self, mut chats: Vec<Chat>, selected: Option<u64>) {
        let mut max_id = 0u64;
        for chat in &mut chats {
            if chat.id > max_id {
                max_id = chat.id;
            }
            // Nobody waits for an answer any more either.
            if chat.is_running() {
                chat.state = ChatState::Stopped;
                let last = chat.messages.last().map_or(chat.started_ms, |message| message.at_ms);
                chat.messages.push(Message::new(Role::Notice, "Hex was closed while it worked, so its work stopped there.", last));
            }
            // The number of a chat has the time in it at which it was made.
            if chat.started_ms < rows::FIRST_MS {
                chat.started_ms = chat.id / 1024;
            }
        }
        self.next_id = max_id;
        self.selected = selected
            .filter(|id| chats.iter().any(|c| c.id == *id))
            .or_else(|| chats.last().map(|c| c.id));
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
        assert_eq!((row.says.as_str(), row.runs, again.tokens), ("Reads the outline of the project", false, 0));
    }

    #[test]
    fn what_is_accepted_leaves_the_list_and_is_counted() {
        let mut fleet = Fleet::default();
        let id = fleet.new_chat(ProviderKind::Codex, 1);
        let chat = fleet.chat_mut(id).unwrap();
        for (path, old, new) in [("a.hor", "one", "two\nthree"), ("b.hor", "", "new"), ("a.hor", "x", "y")] {
            chat.changes.push(FileChange { path: path.into(), tool: "Edit".into(), old: old.into(), new: new.into(), line: None, turn: None });
        }
        chat.accept("a.hor");
        assert_eq!((chat.changes.len(), chat.accepted), (1, [1, 3, 2]));
        chat.accept("b.hor");
        assert_eq!((chat.changes.len(), chat.accepted), (0, [2, 4, 2]));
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
