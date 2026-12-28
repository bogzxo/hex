//! The Agentic workspace as one widget: the chats at the left, the chosen one in the middle with the composer at its foot, and at
//! the right what it has changed.
//!
//! The widget draws a [`ViewSnapshot`] the host hands it and answers with [`AgenticEvent`]s the host drains (`take_events`). It
//! owns only what is the window's own: the text typed, what is searched for, how far things are scrolled, which rows are folded
//! open and what is under the pointer.

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::ops::Range;

use glam::Vec2;
use horizon_core::{Color, Rect};
use horizon_graphics::{Font, Image};
use horizon_input::{Event, InputEvent, Key, MouseButton, Phase, ScrollUnit};
use horizon_ui::look::{State, height, line, parts, space};
use horizon_ui::{ContextMenuEntry, Cursor, EventCtx, Paint, Theme, Widget};

use super::changed::{self, Changed};
use super::mentions::{self, Mention};
use super::model::{EntityChange, FileChange, PermissionMode, PlanItem, ProviderKind, Role, Side};
use super::rows::{Dot, Part};
use super::steps::{LookFrom, Step};
use menu::Menu;

mod ask;
mod composer;
mod context;
mod fleet;
mod menu;
mod names;
mod preview;
mod side;
mod steps;
mod title;
mod transcript;
mod turns;
mod welcome;

pub use ask::ViewAsk;
pub use names::{MOST_NAMES, Named};
pub use preview::ViewPreview;
pub use side::{ViewFrames, ViewHelper, ViewSaw};
pub use turns::QuestionRow;

/// How wide the list of chats is: at least, at first and at most.
const FLEET: [f32; 3] = [200.0, 320.0, 520.0];
/// The same of the column at the right.
const SIDE: [f32; 3] = [320.0, 440.0, 760.0];
/// What the chat gets at least before the column at the right makes room for it.
const STAGE_LEAST: f32 = 420.0;
/// How wide the text of a chat gets, so that its lines can be read.
const COLUMN: f32 = 800.0;
/// How high a line of words is.
const LINE: f32 = height::CHIP;

/// A prompt on a starter card (C# `agents_panel.try_*`).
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

    /// What the card asks the agent.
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

/// What the widget asks the host to do.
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
    DismissDiagnostics,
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
    CloseChat(u64),
    RenameChat(u64, String),
    DuplicateChat(u64),
    CopyTranscript(u64),
    ClearChat(u64),
    RetryFrom {
        chat: u64,
        message: usize,
    },
    PasteComposer,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ViewChat {
    pub id: u64,
    pub title: String,
    pub full_title: Option<String>,
    pub part: Part,
    pub dot: Dot,
    /// What it does or did, below its title.
    pub note: String,
    /// Since when, or when it was over.
    pub when: String,
    pub selected: bool,
    pub running: bool,
    pub has_messages: bool,
    pub unread: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ViewProvider {
    pub kind: ProviderKind,
    pub title: String,
    pub ready: bool,
    pub status: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ViewMessage {
    pub role: Role,
    pub text: String,
    pub error: bool,
    /// The call of a tool of Hex that it is about.
    pub step: Option<Step>,
}

/// Everything the widget draws.
#[derive(Debug, Clone, PartialEq)]
pub struct ViewSnapshot {
    pub chats: Vec<ViewChat>,
    pub providers: Vec<ViewProvider>,
    pub provider: ProviderKind,
    pub selected_chat: Option<u64>,
    /// The title of the selected chat, and what is said about it behind that.
    pub title: String,
    pub about: String,
    /// What is wrong, in place of `about`.
    pub trouble: Option<String>,
    pub messages: Vec<ViewMessage>,
    pub asks: Vec<ViewAsk>,
    /// What is sent when the turn is over.
    pub queued: Vec<String>,
    pub side: Side,
    pub preview: Option<ViewPreview>,
    pub changes: Vec<FileChange>,
    /// The entities that differ in the scenes and prefabs among them, by their paths.
    pub scenes: Vec<(String, Vec<EntityChange>)>,
    pub plan: Vec<PlanItem>,
    pub saw: Vec<ViewSaw>,
    pub frames: Option<ViewFrames>,
    pub helpers: Vec<ViewHelper>,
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
    pub fleet_visible: bool,
    pub filter_active: bool,
    pub diagnostics: Option<(String, Vec<String>)>,
}

impl Default for ViewSnapshot {
    fn default() -> Self {
        Self {
            chats: Vec::new(),
            providers: Vec::new(),
            provider: ProviderKind::Local,
            selected_chat: None,
            title: String::new(),
            about: String::new(),
            trouble: None,
            messages: Vec::new(),
            asks: Vec::new(),
            queued: Vec::new(),
            side: Side::default(),
            preview: None,
            changes: Vec::new(),
            scenes: Vec::new(),
            plan: Vec::new(),
            saw: Vec::new(),
            frames: None,
            helpers: Vec::new(),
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
            fleet_visible: true,
            filter_active: false,
            diagnostics: None,
        }
    }
}

/// A line of typed text with a caret, optionally over several lines.
#[derive(Debug, Clone, Default)]
struct Field {
    text: String,
    caret: usize,
    anchor: usize,
}

impl Field {
    fn insert(&mut self, incoming: &str, multiline: bool) {
        let clean: String = incoming
            .replace("\r\n", "\n")
            .chars()
            .map(|c| {
                if c == '\t' || (c == '\n' && !multiline) {
                    ' '
                } else {
                    c
                }
            })
            .filter(|c| *c == '\n' || !c.is_control())
            .collect();
        if clean.is_empty() {
            return;
        }
        self.remove_selection();
        self.text.insert_str(self.caret, &clean);
        self.caret += clean.len();
        self.anchor = self.caret;
    }

    fn selection(&self) -> Range<usize> {
        self.caret.min(self.anchor)..self.caret.max(self.anchor)
    }

    fn set_caret(&mut self, caret: usize, extend: bool) {
        self.caret = caret;
        if !extend {
            self.anchor = caret;
        }
    }

    fn select_all(&mut self) {
        self.anchor = 0;
        self.caret = self.text.len();
    }

    fn remove_selection(&mut self) -> bool {
        let selection = self.selection();
        if selection.is_empty() {
            return false;
        }
        self.set_caret(selection.start, false);
        self.text.replace_range(selection, "");
        true
    }

    fn back(&mut self) {
        if !self.remove_selection()
            && let Some((i, _)) = self.text[..self.caret].char_indices().next_back()
        {
            self.text.replace_range(i..self.caret, "");
            self.set_caret(i, false);
        }
    }

    fn delete(&mut self) {
        if !self.remove_selection()
            && let Some(c) = self.text[self.caret..].chars().next()
        {
            self.text
                .replace_range(self.caret..self.caret + c.len_utf8(), "");
        }
    }

    fn left(&mut self, extend: bool) {
        let selection = self.selection();
        if !extend && !selection.is_empty() {
            self.set_caret(selection.start, false);
        } else if let Some((i, _)) = self.text[..self.caret].char_indices().next_back() {
            self.set_caret(i, extend);
        }
    }

    fn right(&mut self, extend: bool) {
        let selection = self.selection();
        if !extend && !selection.is_empty() {
            self.set_caret(selection.end, false);
        } else if let Some(c) = self.text[self.caret..].chars().next() {
            self.set_caret(self.caret + c.len_utf8(), extend);
        }
    }

    fn home(&mut self, extend: bool) {
        let start = self.text[..self.caret].rfind('\n').map_or(0, |i| i + 1);
        self.set_caret(start, extend);
    }

    fn end(&mut self, extend: bool) {
        let end = self.text[self.caret..]
            .find('\n')
            .map_or(self.text.len(), |i| self.caret + i);
        self.set_caret(end, extend);
    }

    fn take(&mut self) -> String {
        self.set_caret(0, false);
        std::mem::take(&mut self.text)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Focus {
    Composer,
    Filter,
}

#[derive(Clone, Copy)]
enum Drag {
    Fleet { grab: f32 },
    Side { grab: f32 },
    ComposerHeight { start: f32, height: f32 },
    ComposerSelection,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum MenuTarget {
    Chat(u64),
    Message {
        chat: u64,
        index: usize,
    },
    Code {
        chat: u64,
        index: usize,
        block: usize,
    },
    Composer,
}

struct Interaction {
    hit: Hit,
    hover: f32,
    press: f32,
}

struct RenameChat {
    id: u64,
    field: Field,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Hit {
    NewChat,
    /// The field to search in opens.
    Search,
    Filter,
    ClearFilter,
    Part(Part),
    Chat(u64),
    CloseChat(u64),
    FleetToggle,
    FleetGrip,
    Stop,
    Menu(Menu),
    MenuLine(usize),
    /// The menu between its lines.
    MenuGround,
    SideToggle,
    SideGrip,
    Side(Side),
    AcceptAll,
    RejectAll,
    FoldFile(usize),
    OpenChange(usize),
    AcceptChange(usize),
    RejectChange(usize),
    /// An entity of a changed scene, by the places of both.
    Entity(usize, usize),
    /// A changed scene shows its lines or its entities again.
    AsLines(usize),
    Repairs,
    Answer { ask: usize, which: usize },
    Starter(Starter),
    /// A line of the list of names.
    Name(usize),
    Composer,
    ComposerGrip,
    Send,
    SendLater,
    TakeBack(usize),
    Retry,
    CopyCode(usize, usize),
    ToggleTool(usize),
    LookFrom(usize),
    /// The switch on the image above the changes, and the way from it to the Engine workspace.
    Follow,
    OpenPreview,
    /// What a message of the person names, by the places of both.
    Named(usize, usize),
    RenameInput,
    RenameSave,
    RenameCancel,
    DismissDiagnostics,
}

/// The rectangles of a frame, computed from the bounds and what is shown.
struct Frame {
    fleet: Rect,
    title: Rect,
    title_buttons: Vec<(Rect, Hit)>,
    /// Between the line with the title and the composer.
    content: Rect,
    composer: composer::ComposerFrame,
    /// Empty while it is closed.
    side: Rect,
    hits: Vec<(Rect, Hit)>,
}

pub struct AgenticView {
    /// What the turns changed, to take it back, and the questions beside lines of code.
    turns: turns::TurnsRibbon,
    snap: ViewSnapshot,
    /// The files that the selected chat has changed.
    files: Vec<Changed>,
    mono: Font,
    composer: Field,
    /// The person has written in it since somebody asked.
    written: bool,
    names: names::Names,
    filter: Field,
    focus: Option<Focus>,
    hover: Option<Hit>,
    pressed: Option<Hit>,
    pointer: Option<Vec2>,
    interactions: Vec<Interaction>,
    fleet_width: f32,
    fleet_reveal: f32,
    side_width: f32,
    /// In a window too narrow for it the column at the right takes the place of the chat, as long as this holds.
    side_open: bool,
    /// The last press on a line between two panes, for a double click.
    grip_click: Option<(f64, Vec2)>,
    /// How high the person made the composer.
    composer_height: Option<f32>,
    drag: Option<Drag>,
    rename: Option<RenameChat>,
    menu_target: Cell<Option<MenuTarget>>,
    message_regions: RefCell<Vec<(Rect, MenuTarget)>>,
    open_menu: Option<Menu>,
    /// The parts of the list of chats that are folded.
    closed_parts: HashSet<Part>,
    /// The changed files that the person folded or opened.
    turned_files: HashSet<String>,
    /// Scenes that show their lines and not their entities.
    as_lines: HashSet<String>,
    /// The answer of a question that the keyboard is at.
    answer: Option<(u64, usize)>,
    expanded_tools: HashSet<usize>,
    /// The messages of the transcript as they were last laid out, by their place.
    transcript: RefCell<Vec<transcript::Laid>>,
    /// The images in it.
    shots: steps::Shots,
    /// The last one above the changes, and of which chat it was.
    preview_image: RefCell<Option<(Option<u64>, Image)>>,
    anim_time: f32,
    scroll: Cell<f32>,
    max_scroll: Cell<f32>,
    body_scroll_bounds: Cell<Rect>,
    fleet_scroll: Cell<f32>,
    side_scroll: Cell<f32>,
    side_most: Cell<f32>,
    side_bounds: Cell<Rect>,
    scroll_ease: horizon_ui::motion::ScrollEase,
    fleet_ease: horizon_ui::motion::ScrollEase,
    side_ease: horizon_ui::motion::ScrollEase,
    /// The regions of the last paint; events read them, as they carry no font to lay out with.
    hits: RefCell<Vec<(Rect, Hit)>>,
    stick: bool,
    last_messages: usize,
    events: Vec<AgenticEvent>,
}

impl Default for AgenticView {
    fn default() -> Self {
        Self::new()
    }
}

/// How a part that slides goes on towards `goal`. `true` as long as it isn't there.
fn slide(value: &mut f32, goal: f32, dt: f32) -> bool {
    if *value == goal {
        return false;
    }
    let speed = horizon_ui::Appearance::motion_speed();
    let share = if speed > 0.0 { 1.0 - (-32.0 * dt.max(0.0) * speed).exp() } else { 1.0 };
    *value += (goal - *value) * share;
    if (goal - *value).abs() <= 0.012 {
        *value = goal;
    }
    true
}

/// Goes on with a scroll that the wheel has begun. `true` when it moved.
fn ease(ease: &mut horizon_ui::motion::ScrollEase, scroll: &Cell<f32>, most: f32, ctx: &mut EventCtx, dt: f32) -> bool {
    if !ease.needs_frame() && ease.goal.is_none() {
        return false;
    }
    ease.clamp(most);
    ease.take_needs_frame();
    let before = scroll.get();
    let next = ease.step(before, dt, 1.0).clamp(0.0, most);
    scroll.set(next);
    if next != before {
        ctx.redraw();
    }
    if ease.needs_frame() || ease.goal.is_some() {
        ctx.request_smooth();
    }
    next != before
}

/// Scrolls with the wheel, or by as much as the fingers moved.
fn wheel(ease: &mut horizon_ui::motion::ScrollEase, scroll: &Cell<f32>, most: f32, room: Rect, by: &horizon_input::Scroll, step: f32, ctx: &mut EventCtx) {
    let before = scroll.get().min(most);
    if by.unit == ScrollUnit::Lines {
        ease.wheel(before, -by.delta.y * 3.0 * step, most);
        ctx.request_smooth();
    } else {
        ease.stop();
        scroll.set((before - by.pixels(room.size()).y).clamp(0.0, most));
        ctx.redraw();
    }
}

impl AgenticView {
    pub fn new() -> Self {
        Self {
            snap: ViewSnapshot::default(),
            files: Vec::new(),
            mono: Font::mono(),
            composer: Field::default(),
            written: false,
            filter: Field::default(),
            focus: None,
            hover: None,
            pressed: None,
            pointer: None,
            interactions: Vec::new(),
            fleet_width: FLEET[1],
            fleet_reveal: 1.0,
            side_width: SIDE[1],
            side_open: false,
            grip_click: None,
            composer_height: None,
            names: names::Names::default(),
            drag: None,
            rename: None,
            menu_target: Cell::new(None),
            message_regions: RefCell::new(Vec::new()),
            open_menu: None,
            // The old ones are many, and seldom what somebody looks for.
            closed_parts: HashSet::from([Part::Before]),
            turned_files: HashSet::new(),
            as_lines: HashSet::new(),
            answer: None,
            expanded_tools: HashSet::new(),
            shots: steps::Shots::default(),
            preview_image: RefCell::new(None),
            transcript: RefCell::new(Vec::new()),
            anim_time: 0.0,
            scroll: Cell::new(0.0),
            max_scroll: Cell::new(0.0),
            body_scroll_bounds: Cell::new(Rect::ZERO),
            fleet_scroll: Cell::new(0.0),
            side_scroll: Cell::new(0.0),
            side_most: Cell::new(0.0),
            side_bounds: Cell::new(Rect::ZERO),
            scroll_ease: horizon_ui::motion::ScrollEase::new(),
            fleet_ease: horizon_ui::motion::ScrollEase::new(),
            side_ease: horizon_ui::motion::ScrollEase::new(),
            hits: RefCell::new(Vec::new()),
            stick: true,
            last_messages: 0,
            events: Vec::new(),
            turns: turns::TurnsRibbon::default(),
        }
    }

    /// Hands over what to draw. A transcript that grew stays at the bottom while it is there.
    pub fn set_snapshot(&mut self, snap: ViewSnapshot) {
        // An answer that is being said becomes longer without being another one.
        let end = |snap: &ViewSnapshot| snap.messages.last().map(|message| message.text.len());
        let grew = snap.messages.len() != self.last_messages || snap.asks.len() > self.snap.asks.len() || end(&snap) > end(&self.snap);
        if grew && self.stick {
            self.scroll.set(f32::MAX);
        }
        let is_another = snap.selected_chat != self.snap.selected_chat;
        if is_another || snap.messages.len() < self.last_messages {
            self.transcript.borrow_mut().clear();
            self.expanded_tools.clear();
        }
        if is_another {
            self.message_regions.borrow_mut().clear();
            self.scroll.set(f32::MAX);
            self.max_scroll.set(0.0);
            self.scroll_ease.stop();
            self.turned_files.clear();
            self.as_lines.clear();
            self.open_menu = None;
        }
        if is_another || snap.side != self.snap.side {
            self.side_scroll.set(0.0);
            self.side_ease.stop();
        }
        if is_another || snap.changes != self.snap.changes {
            self.files = changed::of(&snap.changes);
        }
        self.last_messages = snap.messages.len();
        self.snap = snap;
    }

    pub fn take_events(&mut self) -> Vec<AgenticEvent> {
        std::mem::take(&mut self.events)
    }

    /// Puts text in the composer (`@file`, a message that was taken back), and the keyboard in it.
    pub fn set_composer_text(&mut self, text: &str) {
        self.composer.text = text.to_owned();
        self.composer.set_caret(text.len(), false);
        self.composer_height = None;
        self.focus = Some(Focus::Composer);
        self.follow_word();
    }

    pub fn composer_text(&self) -> &str {
        &self.composer.text
    }

    /// Whether the person has written a message since this was asked last.
    pub fn take_written(&mut self) -> bool {
        std::mem::take(&mut self.written) && !self.composer.text.trim().is_empty()
    }

    pub fn focus_composer(&mut self) {
        self.focus = Some(Focus::Composer);
    }

    /// The list of chats gives way in a narrow window, but stays wide enough to read a title.
    fn fleet_width(&self, bounds: Rect) -> f32 {
        let most = (bounds.width - STAGE_LEAST).clamp(FLEET[0], FLEET[2]);
        self.fleet_width.min(most) * self.fleet_reveal
    }

    /// The column at the right, if there is room for it beside the chat.
    fn side_beside(&self, bounds: Rect) -> Option<f32> {
        let room = bounds.width - self.fleet_width(bounds) - STAGE_LEAST;
        (room >= SIDE[0]).then(|| self.side_width.clamp(SIDE[0], room.min(SIDE[2])))
    }

    fn frame(&self, font: &Font, bounds: Rect) -> Frame {
        let fleet = Rect::new(bounds.x, bounds.y, self.fleet_width(bounds), bounds.height);
        let beside = self.side_beside(bounds);
        let right = bounds.right() - beside.unwrap_or(0.0);
        let stage = Rect::new(fleet.right(), bounds.y, (right - fleet.right()).max(0.0), bounds.height);
        let title = Rect::new(stage.x, stage.y, stage.width, title::TITLE);
        let side = match beside {
            Some(wide) => Rect::new(right, bounds.y, wide, bounds.height),
            None if self.side_open => Rect::new(stage.x, title.bottom(), stage.width, (stage.height - title.height).max(0.0)),
            None => Rect::ZERO,
        };
        let wide = (stage.width - space::EDGE * 2.0).clamp(0.0, COLUMN);
        let column = Rect::new((stage.center().x - wide * 0.5).round(), title.bottom(), wide, (stage.height - title.height).max(0.0));
        let composer = self.composer_frame(font, column);
        let content = Rect::new(stage.x, column.y, stage.width, (composer.top() - space::INNER - column.y).max(0.0));

        let mut hits: Vec<(Rect, Hit)> = Vec::new();
        self.fleet_hits(bounds, fleet, &mut hits);
        let title_buttons = self.title_buttons(font, title, beside.is_some());
        hits.extend(title_buttons.iter().copied());
        // A column that covers the chat covers the composer too.
        if side.is_empty() || beside.is_some() {
            self.composer_hits(&composer, &mut hits);
        }
        // Between two panes the pointer finds the line easily.
        let grip = |x: f32| Rect::new(x - space::TIGHT, bounds.y, space::INNER, bounds.height);
        if fleet.width >= FLEET[0] * 0.5 {
            hits.push((grip(fleet.right()), Hit::FleetGrip));
        }
        if beside.is_some() {
            hits.push((grip(side.x), Hit::SideGrip));
        }
        Frame { fleet, title, title_buttons, content, composer, side, hits }
    }

    fn state(&self, hit: Hit) -> State {
        match (self.hover == Some(hit), self.pressed == Some(hit)) {
            (true, true) => State::Pressed,
            (true, false) => State::Over,
            _ => State::Rest,
        }
    }

    fn interaction(&self, hit: Hit) -> f32 {
        self.interactions.iter().find(|motion| motion.hit == hit).map_or(0.0, |motion| 0.6 * motion.hover + 0.4 * motion.press)
    }

    fn step_interactions(&mut self, ctx: &mut EventCtx, dt: f32) {
        let (hovered, pressed) = (self.hover, self.pressed);
        for hit in [hovered, pressed].into_iter().flatten() {
            if !self.interactions.iter().any(|motion| motion.hit == hit) {
                self.interactions.push(Interaction { hit, hover: 0.0, press: 0.0 });
            }
        }
        let mut moves = false;
        self.interactions.retain_mut(|motion| {
            let is_at = [hovered, pressed].map(|at| at == Some(motion.hit));
            moves |= slide(&mut motion.hover, f32::from(is_at[0]), dt);
            moves |= slide(&mut motion.press, f32::from(is_at[1]), dt);
            motion.hover != 0.0 || motion.press != 0.0 || is_at[0] || is_at[1]
        });
        if moves {
            ctx.redraw();
            ctx.request_smooth();
        }
    }

    fn hit_at(&self, point: Vec2) -> Option<Hit> {
        // What was pushed last is drawn last, so it wins.
        self.hits.borrow().iter().rev().find(|(place, _)| place.contains(point)).map(|(_, hit)| *hit)
    }

    fn push_hit(&self, place: Rect, hit: Hit) {
        self.hits.borrow_mut().push((place, hit));
    }

    /// Ends the search and closes its field.
    fn end_search(&mut self) {
        self.filter = Field::default();
        self.events.push(AgenticEvent::Filter(String::new()));
        self.focus = Some(Focus::Composer);
    }

    fn press(&mut self, hit: Hit, ctx: &mut EventCtx) {
        let path = |at: usize| self.files.get(at).map(|file| file.path.clone());
        match hit {
            Hit::NewChat => {
                self.events.push(AgenticEvent::NewChat);
                self.focus_composer();
            }
            Hit::Search if self.searches() => self.end_search(),
            Hit::Search | Hit::Filter => self.focus = Some(Focus::Filter),
            Hit::ClearFilter => self.end_search(),
            Hit::Part(part) => {
                if !self.closed_parts.remove(&part) {
                    self.closed_parts.insert(part);
                }
            }
            Hit::Chat(id) => self.events.push(AgenticEvent::SelectChat(id)),
            Hit::CloseChat(id) => self.events.push(AgenticEvent::CloseChat(id)),
            Hit::FleetToggle => {
                self.events.push(AgenticEvent::ToggleFleet);
                ctx.request_smooth();
            }
            Hit::Stop => self.events.push(AgenticEvent::Stop),
            Hit::Menu(menu) => self.open_menu = (self.open_menu != Some(menu)).then_some(menu),
            Hit::MenuLine(at) => self.take_from_menu(at),
            Hit::SideToggle => self.side_open = !self.side_open,
            Hit::Side(side) => self.events.push(AgenticEvent::Side(side)),
            Hit::AcceptAll => self.events.push(AgenticEvent::AcceptAll),
            Hit::RejectAll => self.events.push(AgenticEvent::RejectAll),
            Hit::FoldFile(at) => {
                if let Some(path) = path(at)
                    && !self.turned_files.remove(&path)
                {
                    self.turned_files.insert(path);
                }
            }
            Hit::OpenChange(at) => self.events.extend(path(at).map(AgenticEvent::OpenFile)),
            Hit::AcceptChange(at) => self.events.extend(path(at).map(AgenticEvent::AcceptChange)),
            Hit::RejectChange(at) => self.events.extend(path(at).map(AgenticEvent::RejectChange)),
            Hit::Repairs => self.events.push(AgenticEvent::Repairs),
            Hit::Follow => self.events.push(AgenticEvent::Follow),
            Hit::OpenPreview => {
                let look = self.snap.preview.as_ref().and_then(|preview| preview.shot.as_ref()).map(|(_, look)| look.clone());
                self.events.extend(look.map(AgenticEvent::LookFrom));
            }
            Hit::Answer { ask, which } => self.give_answer(ask, which),
            Hit::Starter(starter) => {
                self.events.push(AgenticEvent::Send(starter.prompt().to_owned()));
                self.stick = true;
            }
            Hit::Composer => self.focus = Some(Focus::Composer),
            Hit::Send => self.send(false),
            Hit::SendLater => self.send(true),
            Hit::Name(at) => self.take_name(Some(at)),
            Hit::TakeBack(at) => self.events.push(AgenticEvent::TakeBack(at)),
            Hit::Retry => self.events.push(AgenticEvent::Retry),
            Hit::CopyCode(index, block) => {
                if let Some(code) = self.code_at(index, block) {
                    ctx.copy_text(code);
                }
            }
            Hit::ToggleTool(index) => {
                if !self.expanded_tools.remove(&index) {
                    self.expanded_tools.insert(index);
                }
            }
            Hit::LookFrom(index) => {
                let step = self.snap.messages.get(index).and_then(|message| message.step.as_ref());
                self.events.extend(step.and_then(|step| step.look.clone()).map(AgenticEvent::LookFrom));
            }
            Hit::Entity(file, row) => {
                let path = self.files.get(file).map(|file| file.path.clone()).unwrap_or_default();
                if let Some(EntityChange { name, line: Some(line), .. }) = self.entities_of(&path).get(row) {
                    let named = Mention { name: name.clone(), line: Some(*line), path, is_entity: true };
                    self.events.push(AgenticEvent::OpenNamed(named));
                }
            }
            Hit::AsLines(at) => {
                if let Some(path) = self.files.get(at).map(|file| file.path.clone())
                    && !self.as_lines.remove(&path)
                {
                    self.as_lines.insert(path);
                }
            }
            Hit::Named(index, number) => {
                let named = self.snap.messages.get(index).map(|message| mentions::read(&message.text).1).unwrap_or_default();
                self.events.extend(named.into_iter().nth(number).map(AgenticEvent::OpenNamed));
            }
            Hit::RenameSave => self.finish_rename(true),
            Hit::RenameCancel => self.finish_rename(false),
            Hit::DismissDiagnostics => self.events.push(AgenticEvent::DismissDiagnostics),
            Hit::MenuGround | Hit::FleetGrip | Hit::SideGrip | Hit::ComposerGrip | Hit::RenameInput => {}
        }
        ctx.redraw();
    }
}

/// How wide the spaces at the end of `text` are. Its size leaves them out, and something else may stand behind them.
fn behind(font: &Font, text: &str, px: f32) -> f32 {
    let spaces = text.len() - text.trim_end_matches(' ').len();
    if spaces == 0 { 0.0 } else { spaces as f32 * (font.measure("n n", px).x - font.measure("nn", px).x) }
}

fn wrap(font: &Font, text: &str, px: f32, width: f32) -> Vec<String> {
    let mut lines = Vec::new();
    let mut line = String::new();
    for word in text.split(' ') {
        let candidate = if line.is_empty() {
            word.to_owned()
        } else {
            format!("{line} {word}")
        };
        if line.is_empty() || font.measure(&candidate, px).x <= width {
            line = candidate;
        } else {
            lines.push(std::mem::replace(&mut line, word.to_owned()));
        }
        // a single word wider than the line is cut where it stops fitting
        while font.measure(&line, px).x > width {
            let mut cut = 0;
            for (i, c) in line.char_indices() {
                let end = i + c.len_utf8();
                if font.measure(&line[..end], px).x > width {
                    break;
                }
                cut = end;
            }
            if cut == 0 {
                cut = line.chars().next().map_or(line.len(), char::len_utf8);
            }
            if cut >= line.len() {
                break;
            }
            let rest = line.split_off(cut);
            lines.push(std::mem::replace(&mut line, rest));
        }
    }
    lines.push(line);
    lines
}

impl Widget for AgenticView {
    fn tick(&mut self, ctx: &mut EventCtx, dt: f32) {
        self.hover = if ctx.hovered || self.drag.is_some() { self.pointer.and_then(|point| self.hit_at(point)) } else { None };
        self.step_interactions(ctx, dt);
        if slide(&mut self.fleet_reveal, f32::from(self.snap.fleet_visible), dt) {
            ctx.redraw();
            ctx.request_smooth();
        }
        if self.shots.is_loading() {
            ctx.redraw();
        }
        if self.snap.running {
            self.anim_time = (self.anim_time + dt.max(0.0)) % 100.0;
            ctx.redraw();
        }
        let most = self.max_scroll.get();
        if ease(&mut self.scroll_ease, &self.scroll, most, ctx, dt) {
            self.stick = self.scroll.get() >= most - 2.0;
        }
        let most = self.fleet_max_scroll(self.fleet_list(ctx.bounds));
        ease(&mut self.fleet_ease, &self.fleet_scroll, most, ctx, dt);
        ease(&mut self.side_ease, &self.side_scroll, self.side_most.get(), ctx, dt);
    }

    fn accepts_scroll(&self) -> bool {
        true
    }

    fn can_autoscroll_at(&self, bounds: Rect, point: Vec2) -> (bool, bool) {
        if self.rename.is_some() || self.snap.diagnostics.is_some() || self.open_menu.is_some() || !bounds.contains(point) {
            return (false, false);
        }
        let list = self.fleet_list(bounds);
        let can = (list.contains(point) && self.fleet_max_scroll(list) > 0.0)
            || (self.side_bounds.get().contains(point) && self.side_most.get() > 0.0)
            || (self.body_scroll_bounds.get().contains(point) && self.max_scroll.get() > 0.0);
        (false, can)
    }

    fn autoscroll_at(&mut self, bounds: Rect, anchor: Vec2, delta_px: Vec2) -> bool {
        let list = self.fleet_list(bounds);
        let (ease, scroll, most) = if list.contains(anchor) {
            let most = self.fleet_max_scroll(list);
            (&mut self.fleet_ease, &self.fleet_scroll, most)
        } else if self.side_bounds.get().contains(anchor) {
            (&mut self.side_ease, &self.side_scroll, self.side_most.get())
        } else if self.body_scroll_bounds.get().contains(anchor) {
            (&mut self.scroll_ease, &self.scroll, self.max_scroll.get())
        } else {
            return false;
        };
        ease.stop();
        let before = scroll.get().min(most);
        let next = (before + delta_px.y).clamp(0.0, most);
        scroll.set(next);
        self.stick = self.scroll.get() >= self.max_scroll.get() - 2.0;
        next != before
    }

    fn measure(&self, _font: &Font, available: Vec2) -> Vec2 {
        Vec2::new(available.x.max(640.0), available.y.max(360.0))
    }

    fn focusable(&self) -> bool {
        true
    }

    fn accepts_text(&self) -> bool {
        self.focus.is_some() || self.rename.is_some() || self.turns.replying()
    }

    fn cursor(&self, bounds: Rect, point: Vec2) -> Option<Cursor> {
        match self.drag {
            Some(Drag::Fleet { .. } | Drag::Side { .. }) => return Some(Cursor::ResizeHorizontal),
            Some(Drag::ComposerHeight { .. }) => return Some(Cursor::ResizeVertical),
            Some(Drag::ComposerSelection) => return Some(Cursor::Text),
            None => {}
        }
        if !bounds.contains(point) {
            return None;
        }
        if let Some(clickable) = self.turns_cursor(point) {
            return clickable.then_some(Cursor::Pointer);
        }
        match self.hit_at(point)? {
            Hit::FleetGrip | Hit::SideGrip => Some(Cursor::ResizeHorizontal),
            Hit::ComposerGrip => Some(Cursor::ResizeVertical),
            Hit::Composer | Hit::Filter | Hit::RenameInput => Some(Cursor::Text),
            Hit::MenuGround => None,
            _ => Some(Cursor::Pointer),
        }
    }

    fn tooltip_at(&self, bounds: Rect, point: Vec2) -> Option<String> {
        if self.turns_cursor(point).is_some() {
            return None;
        }
        self.hover_tooltip(bounds, point)
    }

    fn context_menu_at(&self, bounds: Rect, point: Vec2) -> Vec<ContextMenuEntry> {
        self.menu_entries(bounds, point)
    }

    fn on_context_menu_action(&mut self, id: &str, ctx: &mut EventCtx) -> bool {
        self.run_menu_action(id, ctx)
    }

    fn paint(&self, ctx: &mut Paint<'_>) {
        let (bounds, t) = (ctx.bounds, *ctx.theme);
        self.fleet_scroll.set(self.fleet_scroll.get().min(self.fleet_max_scroll(self.fleet_list(bounds))));
        let frame = self.frame(ctx.font, bounds);
        self.body_scroll_bounds.set(frame.content);
        self.side_bounds.set(if frame.side.is_empty() { Rect::ZERO } else { Self::side_body(frame.side) });
        self.hits.borrow_mut().clone_from(&frame.hits);
        self.message_regions.borrow_mut().clear();
        ctx.canvas.fill_rect(bounds, t.background);

        let covers = !frame.side.is_empty() && frame.side.x < frame.title.right();
        if !covers {
            self.paint_content(ctx, frame.content);
            self.paint_composer(ctx, &frame);
        }
        self.paint_title(ctx, &frame);
        self.paint_fleet(ctx, &frame);
        self.paint_side(ctx, frame.side);
        // What is over the lines between the panes would hide them, so they come after the panes.
        for (x, hit, is_there) in [(frame.fleet.right(), Hit::FleetGrip, frame.fleet.width > 0.0), (frame.side.x, Hit::SideGrip, !frame.side.is_empty() && !covers)] {
            if is_there {
                let drags = matches!((self.drag, hit), (Some(Drag::Fleet { .. }), Hit::FleetGrip) | (Some(Drag::Side { .. }), Hit::SideGrip));
                let gap = Rect::new(x - line::THIN, bounds.y, line::MARK, bounds.height);
                parts::split_line(ctx.canvas, &t, gap, horizon_ui::containers::SplitAxis::Horizontal, drags || self.hover == Some(hit));
            }
        }
        // The panes lie over what the content pushed at their edges.
        let grips = frame.hits.iter().filter(|(_, hit)| matches!(hit, Hit::FleetGrip | Hit::SideGrip)).copied();
        self.hits.borrow_mut().extend(grips);

        let is_free = self.rename.is_none() && self.snap.diagnostics.is_none() && self.open_menu.is_none() && !covers;
        // Under a dialog or a menu of the view's own the list of turns stays out of the way.
        self.paint_turns(ctx, if is_free { frame.content } else { Rect::ZERO });
        if let Some(menu) = self.open_menu {
            let buttons = frame.title_buttons.iter().chain(&frame.composer.buttons);
            if let Some((button, _)) = buttons.into_iter().find(|(_, hit)| *hit == Hit::Menu(menu)) {
                self.paint_menu(ctx, *button);
            }
        }
        if is_free {
            self.paint_names(ctx, frame.composer.area);
        }
        self.paint_diagnostics(ctx);
        self.paint_rename(ctx);
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) {
        let bounds = ctx.bounds;
        if (self.rename.is_some() && self.rename_event(ctx, event)) || self.handle_drag(ctx, event) || self.turns_event(ctx, event) {
            return;
        }
        match &event.event {
            InputEvent::MouseMotion(_) => self.update_pointer(ctx, event.mouse),
            InputEvent::Pointer(pointer) if pointer.phase == Phase::Move => self.update_pointer(ctx, pointer.position),
            InputEvent::Pointer(pointer) if pointer.phase == Phase::Cancel || (pointer.phase == Phase::Up && pointer.button == MouseButton::Left) => {
                if let Some(pressed) = self.pressed.take() {
                    ctx.release();
                    if pointer.phase == Phase::Up && self.hit_at(pointer.position) == Some(pressed) {
                        self.press(pressed, ctx);
                    }
                    ctx.consume();
                    ctx.request_smooth();
                    ctx.redraw();
                }
            }
            InputEvent::Focus(false) => {
                self.pressed = None;
                self.hover = None;
                self.pointer = None;
                ctx.redraw();
            }
            InputEvent::Scroll(scroll) if bounds.contains(event.mouse) => {
                let (list, side, body) = (self.fleet_list(bounds), self.side_bounds.get(), self.body_scroll_bounds.get());
                if list.contains(event.mouse) {
                    let most = self.fleet_max_scroll(list);
                    wheel(&mut self.fleet_ease, &self.fleet_scroll, most, list, scroll, height::CHIP, ctx);
                } else if side.contains(event.mouse) {
                    wheel(&mut self.side_ease, &self.side_scroll, self.side_most.get(), side, scroll, height::CHIP, ctx);
                } else if body.contains(event.mouse) {
                    let most = self.max_scroll.get();
                    wheel(&mut self.scroll_ease, &self.scroll, most, body, scroll, LINE, ctx);
                    self.stick = self.scroll_ease.goal.unwrap_or_else(|| self.scroll.get()) >= most - 2.0;
                } else {
                    return;
                }
                ctx.consume();
            }
            InputEvent::Pointer(pointer) if pointer.phase == Phase::Down && pointer.button == MouseButton::Left && bounds.contains(pointer.position) => {
                ctx.focus();
                ctx.consume();
                self.update_pointer(ctx, pointer.position);
                self.press_begins(ctx, event.time, pointer.position, event.modifiers.shift);
                ctx.redraw();
                ctx.request_smooth();
            }
            // As with a tab, the middle button closes a chat. Where the list scrolls it scrolls.
            InputEvent::Pointer(pointer) if pointer.phase == Phase::Down && pointer.button == MouseButton::Middle => {
                let list = self.fleet_list(bounds);
                if self.snap.diagnostics.is_none()
                    && self.open_menu.is_none()
                    && list.contains(pointer.position)
                    && self.fleet_max_scroll(list) <= 0.0
                    && let Some(Hit::Chat(id) | Hit::CloseChat(id)) = self.hit_at(pointer.position)
                {
                    self.events.push(AgenticEvent::CloseChat(id));
                    ctx.consume();
                    ctx.redraw();
                }
            }
            InputEvent::Key { key, down: true, .. } => {
                if self.key(ctx, *key, event) {
                    self.follow_word();
                    ctx.consume();
                    ctx.redraw();
                }
            }
            InputEvent::Text(text) | InputEvent::Paste(text) if self.focus.is_some() => {
                if self.focus == Some(Focus::Filter) {
                    self.filter.insert(text, false);
                    self.events.push(AgenticEvent::Filter(self.filter.text.clone()));
                } else {
                    self.paste_composer(text);
                }
                ctx.consume();
                ctx.redraw();
            }
            _ => {}
        }
    }
}

impl AgenticView {
    /// A press of the left button. What isn't dragged or typed into does something when the button is let go.
    fn press_begins(&mut self, ctx: &mut EventCtx, time: f64, point: Vec2, shift: bool) {
        let hit = self.hit_at(point);
        if self.snap.diagnostics.is_some() && hit != Some(Hit::DismissDiagnostics) {
            self.events.push(AgenticEvent::DismissDiagnostics);
            return;
        }
        if self.open_menu.is_some() && !matches!(hit, Some(Hit::Menu(_) | Hit::MenuLine(_) | Hit::MenuGround)) {
            self.open_menu = None;
        }
        match hit {
            Some(Hit::FleetGrip | Hit::SideGrip) => {
                let is_fleet = hit == Some(Hit::FleetGrip);
                let is_second = self.grip_click.take().is_some_and(|(before, at)| (0.0..=0.35).contains(&(time - before)) && at.distance_squared(point) <= 16.0);
                if is_second {
                    if is_fleet { self.fleet_width = FLEET[1] } else { self.side_width = SIDE[1] }
                    return;
                }
                self.grip_click = Some((time, point));
                self.drag = Some(if is_fleet {
                    Drag::Fleet { grab: point.x - ctx.bounds.x - self.fleet_width(ctx.bounds) }
                } else {
                    Drag::Side { grab: ctx.bounds.right() - self.side_beside(ctx.bounds).unwrap_or(0.0) - point.x }
                });
                ctx.capture();
            }
            Some(Hit::ComposerGrip) => {
                let height = self.frame(&ctx.font, ctx.bounds).composer.area.height;
                self.drag = Some(Drag::ComposerHeight { start: point.y, height });
                ctx.capture();
            }
            Some(Hit::Composer) => {
                let composer = self.frame(&ctx.font, ctx.bounds).composer;
                let caret = self.composer_caret_at(&composer, &ctx.font, point);
                self.composer.set_caret(caret, shift && self.focus == Some(Focus::Composer));
                self.focus_composer();
                self.follow_word();
                self.drag = Some(Drag::ComposerSelection);
                ctx.capture();
            }
            Some(Hit::Filter) => {
                self.focus = Some(Focus::Filter);
                self.filter.set_caret(self.filter.text.len(), false);
            }
            Some(hit) => {
                self.pressed = Some(hit);
                ctx.capture();
            }
            None => self.focus = None,
        }
    }

    /// A key that is pressed. `true` when it did something here.
    fn key(&mut self, ctx: &mut EventCtx, key: Key, event: &Event) -> bool {
        let (shift, primary) = (event.modifiers.shift, event.modifiers.primary());
        if key == Key::Escape {
            return self.escape();
        }
        let is_composer = self.focus == Some(Focus::Composer);
        if is_composer && self.has_names() && !shift && !primary {
            match key {
                Key::Up | Key::Down => self.step_name(key == Key::Up),
                Key::Enter | Key::KeypadEnter | Key::Tab => self.take_name(None),
                _ => return self.write(key, shift),
            }
            return true;
        }
        // A question is answered from the keyboard as long as nothing is written.
        if is_composer && self.composer.text.is_empty() && !self.snap.asks.is_empty() {
            match key {
                Key::Tab => return self.step_answer(shift),
                Key::Enter | Key::KeypadEnter => {
                    if let Some(which) = self.chosen_answer() {
                        self.give_answer(0, which);
                    }
                    return true;
                }
                _ => {}
            }
        }
        if is_composer && matches!(key, Key::Up | Key::Down) {
            let composer = self.frame(&ctx.font, ctx.bounds).composer;
            self.composer_step_line(&composer, &ctx.font.clone(), key == Key::Up, shift);
            return true;
        }
        if is_composer && primary {
            let edit = match key {
                Key::A => "composer-select",
                Key::C => "composer-copy",
                Key::X => "composer-cut",
                Key::Enter | Key::KeypadEnter => {
                    self.send(true);
                    return true;
                }
                _ => return false,
            };
            self.edit_composer(edit, ctx);
            return true;
        }
        self.write(key, shift)
    }

    /// A key that writes or moves the caret in the field that has the keyboard.
    fn write(&mut self, key: Key, shift: bool) -> bool {
        let Some(focus) = self.focus else { return false };
        let field = if focus == Focus::Filter { &mut self.filter } else { &mut self.composer };
        match key {
            Key::Enter | Key::KeypadEnter if focus == Focus::Filter => self.focus = Some(Focus::Composer),
            Key::Enter | Key::KeypadEnter if shift => field.insert("\n", true),
            Key::Enter | Key::KeypadEnter => self.send(false),
            Key::Backspace => field.back(),
            Key::Delete => field.delete(),
            Key::Left => field.left(shift),
            Key::Right => field.right(shift),
            Key::Home => field.home(shift),
            Key::End => field.end(shift),
            _ => return false,
        }
        if matches!(key, Key::Enter | Key::KeypadEnter | Key::Backspace | Key::Delete) {
            if focus == Focus::Filter {
                self.events.push(AgenticEvent::Filter(self.filter.text.clone()));
            } else {
                self.composer_height = None;
            }
        }
        true
    }

    /// Closes what is open, from the top, and then stops the agent. `false` when there is nothing to do.
    fn escape(&mut self) -> bool {
        if self.snap.diagnostics.is_some() {
            self.events.push(AgenticEvent::DismissDiagnostics);
        } else if self.open_menu.is_some() {
            self.open_menu = None;
        } else if self.has_names() {
            self.close_names();
        } else if self.searches() {
            self.end_search();
        } else if self.snap.running {
            self.events.push(AgenticEvent::Stop);
        } else if self.focus.is_some() {
            self.focus = None;
        } else {
            return false;
        }
        true
    }

    fn update_pointer(&mut self, ctx: &mut EventCtx, point: Vec2) {
        self.pointer = Some(point);
        let hover = self.hit_at(point);
        if hover != self.hover {
            self.hover = hover;
            ctx.redraw();
            ctx.request_smooth();
        }
    }

    fn handle_drag(&mut self, ctx: &mut EventCtx, event: &Event) -> bool {
        let Some(drag) = self.drag else { return false };
        let point = match &event.event {
            InputEvent::Pointer(pointer) if pointer.phase == Phase::Move => pointer.position,
            InputEvent::MouseMotion(_) => event.mouse,
            InputEvent::Pointer(pointer) if pointer.phase == Phase::Up && pointer.button == MouseButton::Left => {
                self.drag = None;
                ctx.release();
                pointer.position
            }
            InputEvent::Pointer(pointer) if pointer.phase == Phase::Cancel => {
                self.drag = None;
                ctx.release();
                self.update_pointer(ctx, pointer.position);
                ctx.redraw();
                ctx.consume();
                return true;
            }
            InputEvent::Focus(false) => {
                self.drag = None;
                ctx.release();
                ctx.redraw();
                return false;
            }
            _ => return false,
        };
        ctx.redraw();
        ctx.consume();
        if self.pointer == Some(point) {
            return true;
        }
        self.update_pointer(ctx, point);
        if self.grip_click.is_some_and(|(_, from)| from.distance_squared(point) > 16.0) {
            self.grip_click = None;
        }
        match drag {
            Drag::Fleet { grab } => {
                let most = (ctx.bounds.width - STAGE_LEAST).clamp(FLEET[0], FLEET[2]);
                self.fleet_width = (point.x - ctx.bounds.x - grab).clamp(FLEET[0], most);
            }
            Drag::Side { grab } => self.side_width = (ctx.bounds.right() - point.x - grab).clamp(SIDE[0], SIDE[2]),
            Drag::ComposerHeight { start, height } => self.drag_composer(ctx, start, height, point.y),
            Drag::ComposerSelection => {
                let composer = self.frame(&ctx.font, ctx.bounds).composer;
                let caret = self.composer_caret_at(&composer, &ctx.font, point);
                self.composer.set_caret(caret, true);
            }
        }
        ctx.request_smooth();
        true
    }

    /// The middle: what was said, or how to begin.
    fn paint_content(&self, ctx: &mut Paint<'_>, content: Rect) {
        self.max_scroll.set(0.0);
        if content.height <= 0.0 {
            return;
        }
        if self.snap.messages.is_empty() && self.snap.asks.is_empty() {
            self.paint_welcome(ctx, content);
        } else {
            self.paint_transcript(ctx, content);
        }
    }
}
