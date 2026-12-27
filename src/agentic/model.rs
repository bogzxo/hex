//! What the Agentic workspace (C# `Noon`) and its Agents fleet keep: providers, chats, what a chat
//! said and did, the files it changed and its plan. Plain data, no UI and no processes, so it is
//! tested on its own (`Fleet::summary` is the line at the top of the Agents sidebar).

use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use super::steps::Step;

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
    Plan,
    Bypass,
}

impl PermissionMode {
    pub const ALL: [Self; 4] = [Self::Auto, Self::AcceptEdits, Self::Plan, Self::Bypass];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::AcceptEdits => "Accept edits",
            Self::Plan => "Plan",
            Self::Bypass => "Bypass",
        }
    }

    /// Claude Code's `--permission-mode` word.
    pub const fn claude_word(self) -> &'static str {
        match self {
            Self::Auto => "default",
            Self::AcceptEdits => "acceptEdits",
            Self::Plan => "plan",
            Self::Bypass => "bypassPermissions",
        }
    }

    pub fn next(self) -> Self {
        let at = Self::ALL.iter().position(|m| *m == self).unwrap_or(0);
        Self::ALL[(at + 1) % Self::ALL.len()]
    }
}

/// Which of the four views of the stage is up (`Alt+1` to `Alt+4`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash)]
pub enum Stage {
    #[default]
    Chat,
    Inbox,
    Changes,
    Plan,
}

impl Stage {
    pub const ALL: [Self; 4] = [Self::Chat, Self::Inbox, Self::Changes, Self::Plan];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Chat => "Chat",
            Self::Inbox => "Inbox",
            Self::Changes => "Changes",
            Self::Plan => "Plan",
        }
    }

    pub const fn shortcut(self) -> &'static str {
        match self {
            Self::Chat => "Alt+1",
            Self::Inbox => "Alt+2",
            Self::Changes => "Alt+3",
            Self::Plan => "Alt+4",
        }
    }

    pub const fn command(self) -> &'static str {
        match self {
            Self::Chat => "agentic.stage_chat",
            Self::Inbox => "agentic.stage_inbox",
            Self::Changes => "agentic.stage_changes",
            Self::Plan => "agentic.stage_plan",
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
    /// How many tokens the conversation has, and how many fit. 0 where it isn't known.
    #[serde(skip)]
    pub context: [u64; 2],
    pub started_ms: u64,
    pub changes: Vec<FileChange>,
    pub plan: Vec<PlanItem>,
    /// The agent program's own id of this conversation, to carry on with it next turn.
    pub session: Option<String>,
}

impl Chat {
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
            context: [0; 2],
            started_ms: now_ms,
            changes: Vec::new(),
            plan: Vec::new(),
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

    pub fn running(&self) -> usize {
        self.chats.iter().filter(|c| c.is_running()).count()
    }

    pub fn unread(&self) -> u32 {
        self.chats.iter().map(|c| c.unread).sum()
    }

    pub fn cost(&self) -> f64 {
        self.chats.iter().map(|c| c.cost).sum()
    }

    /// `0 agents · 0 running · $0.00 · 0 unread` (C# `noon.summary`, `summary_one` for one).
    pub fn summary(&self) -> String {
        let agents = if self.chats.len() == 1 {
            "1 agent".to_owned()
        } else {
            format!("{} agents", self.chats.len())
        };
        format!(
            "{agents} · {} running · ${:.2} · {} unread",
            self.running(),
            self.cost() + 0.0,
            self.unread()
        )
    }

    /// The chats the filter lets through, those that need the person first, then working ones, then
    /// the rest, each by recency (C# `fleet_needs_you`, `fleet_working`, `fleet_rest`).
    pub fn visible(&self) -> Vec<&Chat> {
        let needle = self.filter.trim().to_lowercase();
        let mut shown: Vec<&Chat> = self
            .chats
            .iter()
            .filter(|c| {
                needle.is_empty()
                    || c.title.to_lowercase().contains(&needle)
                    || c.provider.title().to_lowercase().contains(&needle)
            })
            .collect();
        let rank = |c: &Chat| match c.state {
            ChatState::Waiting => 0,
            ChatState::Working => 1,
            _ => 2,
        };
        shown.sort_by(|a, b| rank(a).cmp(&rank(b)).then(b.started_ms.cmp(&a.started_ms)));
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
    /// interrupted `Working` chat resumes as `Stopped`.
    pub fn restore(&mut self, mut chats: Vec<Chat>, selected: Option<u64>) {
        let mut max_id = 0u64;
        for chat in &mut chats {
            if chat.id > max_id {
                max_id = chat.id;
            }
            if chat.state == ChatState::Working {
                chat.state = ChatState::Stopped;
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
    fn the_summary_says_what_the_screenshot_says() {
        let mut fleet = Fleet::default();
        assert_eq!(fleet.summary(), "0 agents · 0 running · $0.00 · 0 unread");
        let id = fleet.new_chat(ProviderKind::Local, 1);
        assert!(fleet.summary().starts_with("1 agent · "));
        fleet.chat_mut(id).unwrap().state = ChatState::Working;
        fleet.chat_mut(id).unwrap().cost = 0.126;
        fleet.chat_mut(id).unwrap().unread = 2;
        assert_eq!(fleet.summary(), "1 agent · 1 running · $0.13 · 2 unread");
    }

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
    }
}
