//! The Agentic workspace. Horizon UI draws it, as a [`ChatView`]: the chats at the left, the chosen one in the middle with the
//! composer at its foot, and at the right what it has changed.
//!
//! [`Shown`] fills that view from a [`ViewSnapshot`] and from what was said, and turns what the person does there into
//! [`AgenticEvent`]s for the window.

use horizon_ui::chat::{
    ChatCards, ChatComposerEvent, ChatGroup, ChatListEvent, ChatPane, ChatPart, ChatQuestion, ChatRow, ChatStart, ChatView, ChatViewEvent, ChatViewWords, ChatWorkEvent,
};
use horizon_ui::controls::Tool;
use horizon_ui::look::Icon;
use horizon_ui::look::parts::Variant;
use horizon_ui::rich_text::markdown_plain;
use horizon_ui::theme::Tone;

use super::mentions::Mention;
use super::model::{EntityChange, PermissionMode, PlanItem, ProviderKind, Role, Side};
use super::rows::Part;
use super::steps::LookFrom;
use super::undo::TurnSummary;
use crate::app::timed;
use menu::{CHOICES, Does, Pick};

mod composer;
mod menu;
mod messages;
mod past;
mod side;

pub use messages::{ViewRow, ViewSaid};
pub use past::QuestionRow;
pub use side::{ViewFrames, ViewPreview, ViewSaw};

/// The ids of the buttons above a chat, and of the one above the cards.
const STOP: &str = "stop";
const MORE: &str = "more";
const STOP_ALL: &str = "stop-all";

/// The view with the entries that its menus have here.
pub type AgenticView = ChatView<Pick>;

/// What can be asked with one press in a chat in which nobody has said anything.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Starter {
    MapWorkspace,
    ExplainFile,
    RunTests,
}

impl Starter {
    pub const ALL: [Self; 3] = [Self::MapWorkspace, Self::ExplainFile, Self::RunTests];

    pub const fn label(self) -> &'static str {
        match self {
            Self::MapWorkspace => "Map this workspace",
            Self::ExplainFile => "Explain this file",
            Self::RunTests => "Run the tests",
        }
    }

    const fn icon(self) -> Icon {
        match self {
            Self::MapWorkspace => Icon::OUTLINE,
            Self::ExplainFile => Icon::CODE,
            Self::RunTests => Icon::TESTS,
        }
    }

    /// What it asks the agent.
    pub const fn prompt(self) -> &'static str {
        match self {
            Self::MapWorkspace => {
                "Map this workspace: list its main folders and projects, what each is for, and how they depend on one another."
            }
            Self::ExplainFile => {
                "Explain the file I have open: what it is for, its main parts and how it is used."
            }
            Self::RunTests => "Run the tests of this workspace and tell me what failed and why.",
        }
    }
}

/// What the person wants.
#[derive(Debug, Clone, PartialEq)]
pub enum AgenticEvent {
    NewChat,
    SelectChat(u64),
    /// Something else is searched for.
    Filter(String),
    /// This is typed after `@` or `/`, with its sign, or nothing any more.
    LookUp(String),
    Send(String),
    /// The same when the turn that runs is over.
    SendLater(String),
    /// One of those that wait isn't to be sent any more, and comes back to be written on.
    TakeBack(usize),
    Retry,
    Stop,
    /// The answer to a question of the agent.
    Answer {
        question: u64,
        answer: usize,
    },
    /// Another tab of the column at the right.
    Side(Side),
    PickProvider(ProviderKind),
    PickModel(String),
    PickEffort(usize),
    PickMode(PermissionMode),
    AcceptChange(String),
    RejectChange(String),
    AcceptAll,
    RejectAll,
    /// Whether an agent repairs a game that stops without asking.
    Repairs,
    AgentSystems,
    AgentData,
    HarnessCalls,
    AttachFile,
    AttachContext,
    OpenSettings,
    ToggleFleet,
    OpenFile(String),
    /// Something that a message names.
    OpenNamed(Mention),
    /// The Engine workspace shows a scene as a screenshot has it.
    LookFrom(LookFrom),
    /// Hex makes a screenshot after each change of a scene, or doesn't any more.
    Follow,
    /// Take back everything a turn changed.
    UndoTurn(u32),
    /// Take back one file of a turn, by its place in the list.
    UndoFile {
        turn: u32,
        file: usize,
    },
    UndoHunk {
        turn: u32,
        file: usize,
        hunk: usize,
    },
    /// The answer to a question an agent put beside a line.
    AnswerQuestion {
        id: u64,
        answer: String,
    },
    OpenQuestion(u64),
    /// The page of a provider, which only the local one has.
    ProviderDetail(ProviderKind),
    /// These leave the list, with everybody who works for them.
    CloseChats(Vec<u64>),
    StopChats(Vec<u64>),
    /// Stops everybody who works for this chat, and not the chat.
    StopAgents(u64),
    /// Another agent gets the task of this one.
    TryAgain(u64),
    /// The chat with what it has changed beside it.
    ShowChanges(u64),
    /// Takes back all that a chat and its agents have changed.
    UndoChat(u64),
    CopyAnswers(Vec<u64>),
    CopyTask(u64),
    RenameChat(u64, String),
    DuplicateChat(u64),
    CopyTranscript(u64),
    ClearChat(u64),
    RetryFrom {
        chat: u64,
        message: usize,
    },
    Copy(String),
    /// The page behind a link of an answer.
    OpenLink(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct ViewProvider {
    pub kind: ProviderKind,
    pub title: String,
    pub ready: bool,
    pub status: String,
}

/// A chat or an agent as the list shows it, and what can be done with it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ViewChat {
    pub row: ChatRow,
    pub running: bool,
    pub has_messages: bool,
    /// It is over and has said something.
    pub has_answer: bool,
    /// It or somebody who works for it has changed files that nobody has accepted yet.
    pub has_changes: bool,
}

/// What the agents of the chat do, for the tab about them.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ViewWork {
    /// How many agents the chat has.
    pub many: usize,
    /// What all of them took.
    pub says: String,
    pub can_stop: bool,
    pub cards: Vec<ChatCards>,
    pub foot: String,
}

/// Everything the workspace shows, but for what was said and changed in the chat, see [`ViewSaid`].
#[derive(Debug, Clone, PartialEq)]
pub struct ViewSnapshot {
    pub chats: Vec<ViewChat>,
    pub providers: Vec<ViewProvider>,
    pub provider: ProviderKind,
    pub selected_chat: Option<u64>,
    /// The chats that the selected one works for, from the one that nobody has started to the nearest.
    pub above: Vec<(u64, String)>,
    /// The selected chat is an agent, and whether it runs in the program of its chat.
    pub agent: Option<bool>,
    /// The title of the selected chat, and what is said about it behind that.
    pub title: String,
    pub about: String,
    /// What is wrong, in place of `about`.
    pub trouble: Option<String>,
    pub asks: Vec<ChatQuestion>,
    /// What is sent when the turn is over.
    pub queued: Vec<String>,
    pub side: Side,
    pub preview: Option<ViewPreview>,
    /// The entities that differ in the changed scenes and prefabs, by their paths.
    pub scenes: Vec<(String, Vec<EntityChange>)>,
    /// The changed files that may be of somebody else in part, each with what is said about that.
    pub unsure: Vec<(String, String)>,
    pub plan: Vec<PlanItem>,
    pub saw: Vec<ViewSaw>,
    pub frames: Option<ViewFrames>,
    pub work: ViewWork,
    /// Whether an agent repairs a game by itself. `None` in a folder that isn't a game.
    pub repairs: Option<bool>,
    pub model_label: String,
    pub model_value: String,
    pub model_options: Vec<(String, String)>,
    pub effort_label: String,
    pub effort_index: usize,
    pub effort_options: Vec<String>,
    pub mode_value: PermissionMode,
    /// Its program has commands of its own, which a message can begin with.
    pub has_commands: bool,
    pub running: bool,
    /// It or somebody who works for it is at work.
    pub can_stop: bool,
    pub fleet_visible: bool,
    pub filter_active: bool,
}

impl Default for ViewSnapshot {
    fn default() -> Self {
        Self {
            chats: Vec::new(),
            providers: Vec::new(),
            provider: ProviderKind::Local,
            selected_chat: None,
            above: Vec::new(),
            agent: None,
            title: String::new(),
            about: String::new(),
            trouble: None,
            asks: Vec::new(),
            queued: Vec::new(),
            side: Side::default(),
            preview: None,
            scenes: Vec::new(),
            unsure: Vec::new(),
            plan: Vec::new(),
            saw: Vec::new(),
            frames: None,
            work: ViewWork::default(),
            repairs: None,
            model_label: "Default model".to_owned(),
            model_value: String::new(),
            model_options: vec![(String::new(), "Default model".to_owned())],
            effort_label: "Auto".to_owned(),
            effort_index: 0,
            effort_options: vec!["Auto".to_owned()],
            mode_value: PermissionMode::Auto,
            has_commands: false,
            running: false,
            can_stop: false,
            fleet_visible: true,
            filter_active: false,
        }
    }
}

/// The view before it was filled the first time.
#[must_use]
pub fn new_view() -> AgenticView {
    let mut view = AgenticView::new();
    // The old ones are many, and seldom what somebody looks for.
    let group = |part: Part| ChatGroup { name: part.name().to_owned(), tone: if part == Part::NeedsYou { Tone::Warning } else { Tone::Neutral }, starts_closed: part == Part::Before };
    view.list.set_groups(Part::ALL.map(group).to_vec());
    view.composer.offers = composer::offers();
    view.start = ChatStart {
        title: "Ask the agent".to_owned(),
        says: "Say what you want done. The agent reads and changes the project, and you see every step here.".to_owned(),
        starters: Starter::ALL.map(|starter| (starter.icon(), starter.label().to_owned())).to_vec(),
    };
    view.words = ChatViewWords {
        show_list: "Show the Chats".to_owned(),
        show_side: "Changes, plan and other agents".to_owned(),
        edge: "Drag to make it wider, double-click for the usual width".to_owned(),
    };
    view
}

/// What the view shows, to fill only what has become another and to know what a press is about.
#[derive(Default)]
pub struct Shown {
    snap: ViewSnapshot,
    said: messages::Said,
    beside: side::Beside,
    past: past::Past,
    /// Whether there is a button that stops the agent. Before the view was filled first nobody knows.
    has_stop: Option<bool>,
    /// The text of the composer that is known already. Another one was written by the person.
    known: String,
}

impl Shown {
    /// Hands the view over what it shows.
    pub fn fill(&mut self, view: &mut AgenticView, snap: ViewSnapshot, said: &ViewSaid<'_>) {
        if snap.selected_chat != self.snap.selected_chat && view.menu_of().is_some() {
            // What a button of the composer offers belongs to a chat.
            view.close_menu();
        }
        view.list.set_rows(snap.chats.iter().map(|chat| chat.row.clone()).collect(), snap.selected_chat, snap.filter_active);
        view.show_list(snap.fleet_visible);
        let name = if snap.title.is_empty() { "New chat" } else { &snap.title };
        match &snap.trouble {
            Some(trouble) => view.title.set(&snap.above, name, trouble, Tone::Warning),
            None => view.title.set(&snap.above, name, &snap.about, Tone::Neutral),
        }
        if self.has_stop != Some(snap.can_stop) {
            self.has_stop = Some(snap.can_stop);
            let stop = Tool::new(STOP, "Stop").with_variant(Variant::Secondary).with_tip("Stop the agent (Esc)");
            let more = Tool::new(MORE, "").with_icon(Some(Icon::MORE)).with_tip("More");
            view.set_tools(if snap.can_stop { vec![stop] } else { Vec::new() }, vec![more]);
        }
        view.takes_escape = snap.can_stop;
        timed("the messages of a chat", "fill", || self.said.fill(&mut view.said, snap.selected_chat, said));
        view.said.ask(snap.asks.clone(), snap.running);
        view.composer.set(composer::composing(&snap));
        timed("the changes of a chat", "fill", || self.beside.fill(&mut view.side, &snap, &said.changes));
        let at = |side: Side| Side::ALL.iter().position(|one| *one == side);
        view.set_tabs(side::tabs(&snap, self.beside.files()), at(snap.side).unwrap_or_default(), at(Side::Agents));
        let stop = Tool::new(STOP_ALL, "Stop All").with_variant(Variant::Secondary).with_tip("Stop all agents of this chat");
        view.work.set_head(&snap.work.says, if snap.work.can_stop { vec![stop] } else { Vec::new() });
        view.work.set(snap.work.cards.clone(), snap.selected_chat.filter(|_| snap.agent.is_some()), &snap.work.foot);
        self.snap = snap;
    }

    /// The turns that can still be taken back, newest first.
    pub fn set_turns(&mut self, view: &mut AgenticView, turns: Vec<TurnSummary>) {
        self.past.set_turns(&mut view.past, turns);
    }

    /// The questions beside lines of code that wait for an answer.
    pub fn set_questions(&mut self, view: &mut AgenticView, questions: Vec<QuestionRow>) {
        self.past.set_questions(&mut view.past, questions);
    }

    /// Puts a text into the composer that the person hasn't written there (`@file`, a message that was taken back), and the
    /// keyboard with it.
    pub fn write(&mut self, view: &mut AgenticView, text: &str) {
        view.composer.set_text(text);
        view.go_to(ChatPane::Composer);
        text.clone_into(&mut self.known);
    }

    /// Whether the person has written a message since this was asked last.
    pub fn take_written(&mut self, view: &AgenticView) -> bool {
        let text = view.composer.text();
        if text == self.known {
            return false;
        }
        text.clone_into(&mut self.known);
        !text.trim().is_empty()
    }

    /// What the person wants since this was asked last. What is only about the view is done here.
    pub fn hear(&mut self, view: &mut AgenticView) -> Vec<AgenticEvent> {
        let mut wants = Vec::new();
        for event in view.take_events() {
            self.heard(view, event, &mut wants);
        }
        for pick in view.take_picked() {
            self.picked(view, pick, &mut wants);
        }
        wants
    }

    fn heard(&mut self, view: &mut AgenticView, event: ChatViewEvent, wants: &mut Vec<AgenticEvent>) {
        let at_point = |at: glam::Vec2| horizon_core::Rect::new(at.x, at.y, 0.0, 0.0);
        match event {
            ChatViewEvent::List(event) => match event {
                ChatListEvent::New => wants.push(AgenticEvent::NewChat),
                ChatListEvent::Open(id) => wants.push(AgenticEvent::SelectChat(id)),
                ChatListEvent::Close(id) => wants.push(AgenticEvent::CloseChats(vec![id])),
                ChatListEvent::Search(text) => wants.push(AgenticEvent::Filter(text)),
                ChatListEvent::Rename(id, name) => wants.push(AgenticEvent::RenameChat(id, name)),
                ChatListEvent::Menu(chats, at) => view.open_menu(menu::of_chats(&self.snap, &view.list, &chats), at_point(at), None),
            },
            ChatViewEvent::Above(id) => wants.push(AgenticEvent::SelectChat(id)),
            ChatViewEvent::Tool(id, _) if id == STOP => wants.push(AgenticEvent::Stop),
            ChatViewEvent::Tool(_, place) => view.open_menu(menu::more(&self.snap, &view.list), place, None),
            ChatViewEvent::Past(event) => wants.extend(self.past.wants(&mut view.past, event)),
            ChatViewEvent::Said(event) => wants.extend(self.said.wants(event)),
            ChatViewEvent::Composer(event) => match event {
                ChatComposerEvent::Send { text, by: 0 } => wants.push(AgenticEvent::Send(text)),
                ChatComposerEvent::Send { text, .. } => wants.push(AgenticEvent::SendLater(text)),
                ChatComposerEvent::Choose(at, place) => {
                    if let Some(choice) = CHOICES.get(at) {
                        view.open_menu(menu::of_choice(&self.snap, *choice), place, Some(at));
                    }
                }
                ChatComposerEvent::TakeBack(at) => wants.push(AgenticEvent::TakeBack(at)),
                ChatComposerEvent::LookUp(asked) => wants.push(AgenticEvent::LookUp(asked)),
                ChatComposerEvent::Offer(id) if id == composer::OPEN_FILE => wants.push(AgenticEvent::AttachContext),
                ChatComposerEvent::Offer(id) if id == composer::FILE => wants.push(AgenticEvent::AttachFile),
                ChatComposerEvent::Offer(_) => {}
            },
            ChatViewEvent::Side(event) => wants.extend(side::wants(view.side.pieces(), &self.snap, event)),
            ChatViewEvent::Work(event) => match event {
                ChatWorkEvent::Open(id) => wants.push(AgenticEvent::SelectChat(id)),
                ChatWorkEvent::Tool(_) => wants.extend(self.snap.selected_chat.map(AgenticEvent::StopAgents)),
                ChatWorkEvent::Menu(id, at) => view.open_menu(menu::of_chats(&self.snap, &view.list, &[id]), at_point(at), None),
            },
            ChatViewEvent::Menu(part, place) => {
                let (ChatPart::Entry(entry) | ChatPart::Code { entry, .. }) = part;
                if self.said.message(entry).is_some() {
                    view.open_menu(menu::of_part(&self.snap, &self.said, part), place, None);
                }
            }
            ChatViewEvent::Tab(at) => wants.extend(Side::ALL.get(at).copied().map(AgenticEvent::Side)),
            ChatViewEvent::Starter(at) => wants.extend(Starter::ALL.get(at).map(|starter| AgenticEvent::Send(starter.prompt().to_owned()))),
            ChatViewEvent::ShowList => wants.push(AgenticEvent::ToggleFleet),
            ChatViewEvent::Escape => wants.push(AgenticEvent::Stop),
        }
    }

    fn picked(&mut self, view: &mut AgenticView, pick: Pick, wants: &mut Vec<AgenticEvent>) {
        match pick {
            Pick::Says(event) => {
                if matches!(event, AgenticEvent::ShowChanges(_)) {
                    view.show_side();
                }
                wants.push(event);
            }
            Pick::Rename(id) => {
                if !self.snap.fleet_visible {
                    wants.push(AgenticEvent::ToggleFleet);
                    view.show_list(true);
                }
                view.go_to(ChatPane::List);
                view.list.rename(id);
            }
            Pick::Write(id) => {
                wants.push(AgenticEvent::SelectChat(id));
                view.go_to(ChatPane::Composer);
            }
            Pick::Fold(id, is_open) => view.list.fold(id, is_open),
            // Another chat may have come to the front while the menu was open.
            Pick::Of { chat, entry, does } if chat == self.snap.selected_chat => wants.extend(self.does(view, entry, does)),
            Pick::Of { .. } => {}
        }
    }

    /// Does something with an entry of the chat.
    fn does(&self, view: &mut AgenticView, entry: usize, does: Does) -> Option<AgenticEvent> {
        let (at, message) = self.said.message(entry)?;
        // Only answers are written in Markdown.
        let plain = || if message.role == Role::Agent { markdown_plain(&message.text) } else { message.text.clone() };
        match does {
            Does::CopyText => return Some(AgenticEvent::Copy(plain())),
            Does::CopyMarkdown => return Some(AgenticEvent::Copy(message.text.clone())),
            Does::CopyCode(block) => return view.said.code(entry, block).map(AgenticEvent::Copy),
            Does::Retry => return Some(AgenticEvent::RetryFrom { chat: self.snap.selected_chat?, message: at }),
            Does::Quote => {
                let quote: String = plain().lines().map(|line| format!("> {line}\n")).collect();
                view.composer.insert_lines(&quote);
            }
            Does::InsertCode(block) => {
                let code = view.said.code(entry, block)?;
                view.composer.insert_lines(&code);
            }
        }
        view.go_to(ChatPane::Composer);
        None
    }
}

#[cfg(test)]
mod tests;
