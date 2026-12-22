//! The Agentic workspace (C# `Noon`) as one widget: the Agents fleet on the left, the stage in the
//! middle (Chat, Inbox, Changes, Plan under four pill tabs, the provider and model picker, the
//! "Ask the agent" welcome with its starter cards or the transcript) and the composer at the foot.
//!
//! The widget draws a [`ViewSnapshot`] the host hands it and answers with [`AgenticEvent`]s the host
//! drains (`take_events`); it owns only what is the window's own: the text typed, the filter, the
//! scroll positions, which rows are folded open and what is under the pointer.
//!
//! Proportions follow the C# screenshot (`cs_agentic.png`): a 300 px fleet, a stage column of at
//! most 920 px centred in the rest, a 96 px composer.

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::ops::Range;

use glam::Vec2;
use horizon_core::{Color, Rect};
use horizon_graphics::Font;
use horizon_input::{Event, InputEvent, Key, MouseButton, Phase, ScrollUnit};
use horizon_ui::{ContextMenuEntry, Cursor, EventCtx, Paint, Theme, Widget};

use super::markdown::{
    InlineSpan, MdBlock, SyntaxKind, diff_changed_spans, parse_markdown, tokenize_code_line,
};
use super::model::{ChatState, PermissionMode, PlanItem, PlanState, ProviderKind, Role, Stage};

mod context;
mod turns;

pub use turns::QuestionRow;

const DEFAULT_FLEET_W: f32 = 280.0;
const MIN_FLEET_W: f32 = 190.0;
const MAX_FLEET_W: f32 = 520.0;
const MIN_STAGE_W: f32 = 350.0;
const STAGE_MAX_W: f32 = 920.0;
const TRANSCRIPT_MAX_W: f32 = 760.0;
const STATUS_ROW_H: f32 = 28.0;
const CHAT_ROW_H: f32 = 52.0;
const FLEET_LIST_TOP: f32 = 100.0;
const FLEET_LIST_BOTTOM: f32 = 6.0;
const INBOX_ROW_H: f32 = 48.0;
const PAD: f32 = 14.0;
const FONT_PX: f32 = 13.0;
const SMALL_PX: f32 = 11.0;
const TITLE_PX: f32 = 14.0;
const LINE_H: f32 = 18.0;
const COMPOSER_MIN_H: f32 = 72.0;
const COMPOSER_MAX_H: f32 = 320.0;
const CHANGES_COLLAPSE_LINES: usize = 24;

fn is_dark_theme(theme: &Theme) -> bool {
    let b = theme.background;
    0.299 * b.r + 0.587 * b.g + 0.114 * b.b < 0.5
}

fn on_accent_fg(theme: &Theme) -> Color {
    let a = theme.accent;
    let lum = 0.299 * a.r + 0.587 * a.g + 0.114 * a.b;
    let o = theme.on_accent;
    let olum = 0.299 * o.r + 0.587 * o.g + 0.114 * o.b;
    if (lum - olum).abs() < 0.25 {
        if lum > 0.55 {
            theme.background
        } else {
            Color::WHITE
        }
    } else {
        o
    }
}

fn subtle_shadow(theme: &Theme, alpha: f32) -> Color {
    Color::BLACK.with_alpha(if is_dark_theme(theme) {
        alpha
    } else {
        alpha * 0.35
    })
}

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
    /// The filter box changed.
    Filter(String),
    Send(String),
    Retry,
    Starter(Starter),
    Stop,
    Stage(Stage),
    PickProvider(ProviderKind),
    CycleModel,
    PickModel(String),
    CycleEffort,
    PickEffort(usize),
    CycleMode,
    PickMode(PermissionMode),
    AcceptChange(String),
    RejectChange(String),
    DismissDiagnostics,
    AgentSystems,
    AgentData,
    HarnessCalls,
    AttachFile,
    AttachContext,
    OpenSettings,
    ToggleFleet,
    CopyLast,
    OpenFile(String),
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
    /// A provider row was folded open: its detail is shown under it.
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
    pub provider: ProviderKind,
    pub selected: bool,
    pub running: bool,
    pub has_messages: bool,
    pub needs_me: bool,
    pub unread: u32,
    pub state: ChatState,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ViewProvider {
    pub kind: ProviderKind,
    pub title: String,
    pub ready: bool,
    pub status: String,
    /// What is wrong, when it is not ready.
    pub detail: Option<String>,
    /// Optional usage-limit percentages (`0..=100`) and harness token savings.
    pub session_pct: Option<u8>,
    pub weekly_pct: Option<u8>,
    pub tokens_saved: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ViewMessage {
    pub role: Role,
    pub text: String,
    pub error: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ViewChange {
    pub path: String,
    pub tool: String,
    pub old: String,
    pub new: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ViewInbox {
    pub chat: u64,
    pub title: String,
    pub why: String,
}

/// Everything the widget draws.
#[derive(Debug, Clone, PartialEq)]
pub struct ViewSnapshot {
    pub summary: String,
    pub chats: Vec<ViewChat>,
    pub recent_chats: Vec<(u64, String)>,
    pub providers: Vec<ViewProvider>,
    pub provider: ProviderKind,
    pub status_line: String,
    pub status_is_error: bool,
    pub stage: Stage,
    pub selected_chat: Option<u64>,
    pub messages: Vec<ViewMessage>,
    pub changes: Vec<ViewChange>,
    pub plan: Vec<PlanItem>,
    pub inbox: Vec<ViewInbox>,
    pub model_label: String,
    pub model_value: String,
    pub model_options: Vec<(String, String)>,
    pub effort_label: String,
    pub effort_index: usize,
    pub effort_options: Vec<String>,
    pub mode_label: String,
    pub mode_value: PermissionMode,
    pub harness_calls: usize,
    pub harness_saved_tokens: u64,
    pub running: bool,
    pub fleet_visible: bool,
    pub filter_active: bool,
    pub diagnostics: Option<(String, Vec<String>)>,
}

impl Default for ViewSnapshot {
    fn default() -> Self {
        Self {
            summary: "0 agents · 0 running · $0.00 · 0 unread".to_owned(),
            chats: Vec::new(),
            recent_chats: Vec::new(),
            providers: Vec::new(),
            provider: ProviderKind::Local,
            status_line: "ready".to_owned(),
            status_is_error: false,
            stage: Stage::Chat,
            selected_chat: None,
            messages: Vec::new(),
            changes: Vec::new(),
            plan: Vec::new(),
            inbox: Vec::new(),
            model_label: "Default model".to_owned(),
            model_value: String::new(),
            model_options: vec![(String::new(), "Default model".to_owned())],
            effort_label: "Auto".to_owned(),
            effort_index: 0,
            effort_options: vec!["Auto".to_owned()],
            mode_label: "Auto".to_owned(),
            mode_value: PermissionMode::Auto,
            harness_calls: 0,
            harness_saved_tokens: 0,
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ComposerMenu {
    Model,
    Effort,
    Mode,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Hit {
    NewChat,
    SystemsLink,
    FleetToggle,
    FleetPlus,
    Filter,
    ClearFilter,
    FleetGrip,
    ComposerGrip,
    RenameInput,
    RenameSave,
    RenameCancel,
    Chat(u64),
    CloseChat(u64),
    ProviderRow(usize),
    SystemsHeader,
    Harness,
    AgentData,
    Tab(Stage),
    ProviderPicker,
    ProviderOption(usize),
    History,
    RecentChat(u64),
    Starter(Starter),
    Composer,
    Attach,
    AttachContext,
    Settings,
    ModelPill,
    EffortPill,
    ModePill,
    MenuOption(ComposerMenu, usize),
    Send,
    Retry,
    CopyLast,
    CopyCode(usize, usize),
    CopyMessage(usize),
    OpenChangesStage,
    ToggleTool(usize),
    OpenChange(usize),
    AcceptChange(usize),
    RejectChange(usize),
    ToggleChangeExpand(usize),
    InboxRow(u64),
    DismissDiagnostics,
}

/// The rectangles of a frame, computed from the bounds and what is shown.
struct Frame {
    fleet: Rect,
    stage: Rect,
    column: Rect,
    tabs_y: f32,
    picker: Rect,
    history: Rect,
    status_row: Rect,
    content: Rect,
    composer: Rect,
    composer_input: Rect,
    composer_lines: Vec<Range<usize>>,
    toolbar_y: f32,
    compact_tabs: bool,
    pill_rects: [Rect; 3],
    hits: Vec<(Rect, Hit)>,
}

pub struct AgenticView {
    /// The turn-history ribbon and the agents' questions.
    turns: turns::TurnsRibbon,
    snap: ViewSnapshot,
    icon_font: Option<Font>,
    composer: Field,
    filter: Field,
    focus: Option<Focus>,
    hover: Option<Hit>,
    pressed: Option<Hit>,
    pointer: Option<Vec2>,
    interactions: Vec<Interaction>,
    fleet_width: f32,
    fleet_reveal: f32,
    fleet_click: Option<(f64, Vec2)>,
    composer_max_height: f32,
    composer_manual_height: Option<f32>,
    drag: Option<Drag>,
    rename: Option<RenameChat>,
    menu_target: Cell<Option<MenuTarget>>,
    message_regions: RefCell<Vec<(Rect, MenuTarget)>>,
    picker_open: bool,
    history_open: bool,
    systems_popover_open: bool,
    open_menu: Option<ComposerMenu>,
    expanded_changes: HashSet<String>,
    expanded_tools: HashSet<usize>,
    /// The messages of the transcript as they were last laid out, by their place.
    transcript: RefCell<Vec<MessageLayout>>,
    anim_time: f32,
    folded: Vec<ProviderKind>,
    scroll: Cell<f32>,
    max_scroll: Cell<f32>,
    body_scroll_bounds: Cell<Rect>,
    fleet_scroll: Cell<f32>,
    scroll_ease: horizon_ui::motion::ScrollEase,
    fleet_ease: horizon_ui::motion::ScrollEase,
    /// The regions of the last paint; events read them, as they carry no font to lay out with.
    hits: RefCell<Vec<(Rect, Hit)>>,
    merged_paths: RefCell<Vec<String>>,
    stick: bool,
    last_messages: usize,
    events: Vec<AgenticEvent>,
}

/// The room above and below the text of a message of the user's.
const BUBBLE_PAD_Y: f32 = 10.0;

/// What the layout of a message depends on, but for the message itself.
#[derive(Clone, Copy, PartialEq, Eq)]
struct LayoutKey {
    col_w: u32,
    ui_font: usize,
    mono_font: usize,
    expanded: bool,
}

/// A message of the transcript as it was laid out, and what it was laid out from.
struct MessageLayout {
    key: LayoutKey,
    role: Role,
    error: bool,
    text: String,
    entry: TranscriptEntry,
    /// The fonts of `key`, which are told apart by a number that is only theirs while they live.
    _fonts: [Font; 2],
}

impl MessageLayout {
    fn is_of(&self, message: &ViewMessage, key: LayoutKey) -> bool {
        self.key == key
            && self.role == message.role
            && self.error == message.error
            && self.text == message.text
    }
}

struct TranscriptFonts<'a> {
    ui: &'a Font,
    semi: &'a Font,
    mono: &'a Font,
}

#[derive(Clone)]
enum SpanLayout {
    Run {
        text: String,
        x: f32,
        w: f32,
        bold: bool,
        italic: bool,
        code: bool,
    },
}

fn layout_spans(
    ui_font: &Font,
    semi_font: &Font,
    mono_font: &Font,
    spans: &[InlineSpan],
    px: f32,
    max_w: f32,
) -> Vec<Vec<SpanLayout>> {
    let mut rows: Vec<Vec<SpanLayout>> = vec![Vec::new()];
    let mut x = 0.0_f32;
    let code_px = (px - 0.5).max(10.5);
    for span in spans {
        let (bold, italic, code) = match span {
            InlineSpan::Text(_) => (false, false, false),
            InlineSpan::Bold(_) => (true, false, false),
            InlineSpan::Italic(_) => (false, true, false),
            InlineSpan::Code(_) => (false, false, true),
        };
        if code {
            let s = span.as_str();
            let pill_w = mono_font.measure(s, code_px).x + 8.0;
            if x > 0.0 && x + pill_w > max_w {
                rows.push(Vec::new());
                x = 0.0;
            }
            rows.last_mut().expect("row").push(SpanLayout::Run {
                text: s.to_owned(),
                x,
                w: pill_w,
                bold: false,
                italic: false,
                code: true,
            });
            x += pill_w + 2.0;
            continue;
        }
        let f = if bold { semi_font } else { ui_font };
        let s = span.as_str();
        for piece in s.split_inclusive(' ') {
            let pw = f.measure(piece, px).x;
            if x > 0.0 && x + pw > max_w && piece.trim() != "" {
                rows.push(Vec::new());
                x = 0.0;
            }
            let text = if x == 0.0 {
                piece.trim_start().to_owned()
            } else {
                piece.to_owned()
            };
            if text.is_empty() {
                continue;
            }
            let w = f.measure(&text, px).x;
            rows.last_mut().expect("row").push(SpanLayout::Run {
                text,
                x,
                w,
                bold,
                italic,
                code: false,
            });
            x += w;
        }
    }
    rows
}

enum RenderedMd {
    Heading {
        px: f32,
        lh: f32,
        rows: Vec<Vec<SpanLayout>>,
    },
    Para {
        rows: Vec<Vec<SpanLayout>>,
    },
    List {
        indent: f32,
        marker: String,
        rows: Vec<Vec<SpanLayout>>,
    },
    Quote {
        rows: Vec<Vec<SpanLayout>>,
    },
    Code {
        lang: String,
        lines: Vec<String>,
    },
    Table {
        col_w: f32,
        headers: Vec<String>,
        rows: Vec<Vec<String>>,
    },
    Rule,
}

impl RenderedMd {
    fn height(&self) -> f32 {
        match self {
            Self::Heading { lh, rows, .. } => rows.len() as f32 * *lh + 10.0,
            Self::Para { rows } => rows.len() as f32 * 20.0 + 6.0,
            Self::List { rows, .. } => rows.len() as f32 * 20.0 + 4.0,
            Self::Quote { rows } => rows.len() as f32 * 20.0 + 10.0,
            Self::Code { lines, .. } => 28.0 + 12.0 + lines.len() as f32 * 17.0,
            Self::Table { rows, .. } => 28.0 + rows.len() as f32 * 25.0 + 8.0,
            Self::Rule => 14.0,
        }
    }
}

/// One message laid out for a width: everything of it that does not depend on where it is
/// scrolled to, what is hovered or the colours.
enum TranscriptEntry {
    User {
        lines: Vec<String>,
        max_w: f32,
        h: f32,
    },
    Error {
        lines: Vec<String>,
        h: f32,
    },
    Notice {
        lines: Vec<String>,
        h: f32,
    },
    Tool {
        msg_idx: usize,
        title: String,
        summary: String,
        output: String,
        expanded: bool,
        failed: bool,
        h: f32,
    },
    Agent {
        msg_idx: usize,
        blocks: Vec<RenderedMd>,
        h: f32,
    },
}

/// Breaks a message into the lines and blocks it is painted as.
fn lay_out_message(
    fonts: &TranscriptFonts<'_>,
    msg_idx: usize,
    m: &ViewMessage,
    expanded: bool,
    bubble_inner_w: f32,
    text_w: f32,
) -> TranscriptEntry {
    use TranscriptEntry as Entry;

    let (ui_font, semi_font, mono_font) = (fonts.ui, fonts.semi, fonts.mono);
    if m.error {
        let mut lines = Vec::new();
        for line in m.text.split('\n') {
            lines.extend(wrap(ui_font, line, FONT_PX, (text_w - 28.0).max(80.0)));
        }
        let h = lines.len() as f32 * LINE_H + 54.0;
        return Entry::Error { lines, h };
    }
    match m.role {
        Role::User => {
            let mut lines = Vec::new();
            for line in m.text.split('\n') {
                lines.extend(wrap(ui_font, line, FONT_PX, bubble_inner_w));
            }
            let max_w = lines
                .iter()
                .map(|l| ui_font.measure(l, FONT_PX).x)
                .fold(0.0_f32, f32::max);
            let h = lines.len() as f32 * LINE_H + BUBBLE_PAD_Y * 2.0;
            Entry::User { lines, max_w, h }
        }
        Role::Notice => {
            let mut lines = Vec::new();
            for line in m.text.split('\n') {
                lines.extend(wrap(ui_font, line, SMALL_PX + 1.0, text_w));
            }
            let h = lines.len() as f32 * 16.0 + 6.0;
            Entry::Notice { lines, h }
        }
        Role::Tool => {
            let mut it = m.text.splitn(2, '\n');
            let first = it.next().unwrap_or("tool").trim();
            let rest = it.next().unwrap_or("").trim().to_owned();
            let mut parts = first.splitn(2, ' ');
            let title = parts.next().unwrap_or("tool").to_owned();
            let summary = parts.next().unwrap_or("").trim().to_owned();
            let failed = m.text.to_ascii_lowercase().contains("error:")
                || m.text.to_ascii_lowercase().contains("failed");
            let expanded = expanded && !rest.is_empty();
            let out_lines = if expanded {
                rest.lines().take(18).count()
            } else {
                0
            };
            let h = 32.0
                + if expanded {
                    12.0 + out_lines as f32 * 16.0
                } else {
                    0.0
                };
            Entry::Tool {
                msg_idx,
                title,
                summary,
                output: rest,
                expanded,
                failed,
                h,
            }
        }
        Role::Agent => {
            let parsed = parse_markdown(&m.text);
            let mut blocks = Vec::with_capacity(parsed.len());
            for b in parsed {
                match b {
                    MdBlock::Heading { level, spans } => {
                        let (px, lh) = match level {
                            1 => (18.0, 26.0),
                            2 => (15.0, 22.0),
                            _ => (14.0, 20.0),
                        };
                        let rows = layout_spans(ui_font, semi_font, mono_font, &spans, px, text_w);
                        blocks.push(RenderedMd::Heading { px, lh, rows });
                    }
                    MdBlock::Paragraph(spans) => {
                        let rows =
                            layout_spans(ui_font, semi_font, mono_font, &spans, 13.5, text_w);
                        blocks.push(RenderedMd::Para { rows });
                    }
                    MdBlock::ListItem {
                        marker,
                        depth,
                        spans,
                        ..
                    } => {
                        let indent = 18.0 + depth as f32 * 16.0;
                        let rows = layout_spans(
                            ui_font,
                            semi_font,
                            mono_font,
                            &spans,
                            13.5,
                            (text_w - indent).max(60.0),
                        );
                        blocks.push(RenderedMd::List {
                            indent,
                            marker,
                            rows,
                        });
                    }
                    MdBlock::Blockquote(spans) => {
                        let rows = layout_spans(
                            ui_font,
                            semi_font,
                            mono_font,
                            &spans,
                            13.5,
                            (text_w - 18.0).max(60.0),
                        );
                        blocks.push(RenderedMd::Quote { rows });
                    }
                    MdBlock::CodeBlock { lang, code } => {
                        let lines: Vec<String> = if code.is_empty() {
                            vec![String::new()]
                        } else {
                            code.lines().map(str::to_owned).collect()
                        };
                        blocks.push(RenderedMd::Code { lang, lines });
                    }
                    MdBlock::Table { headers, rows } => {
                        let cols = headers.len().max(1);
                        let cw = (text_w / cols as f32).max(64.0);
                        let h_text: Vec<String> = headers
                            .iter()
                            .map(|c| c.iter().map(InlineSpan::as_str).collect::<String>())
                            .collect();
                        let r_text: Vec<Vec<String>> = rows
                            .iter()
                            .map(|r| {
                                r.iter()
                                    .map(|c| c.iter().map(InlineSpan::as_str).collect::<String>())
                                    .collect()
                            })
                            .collect();
                        blocks.push(RenderedMd::Table {
                            col_w: cw,
                            headers: h_text,
                            rows: r_text,
                        });
                    }
                    MdBlock::Rule => blocks.push(RenderedMd::Rule),
                }
            }
            let body_h: f32 = blocks.iter().map(RenderedMd::height).sum();
            // Add space for compact action row (Copy / Retry / Changes)
            let h = body_h + 30.0;
            Entry::Agent { msg_idx, blocks, h }
        }
    }
}

impl Default for AgenticView {
    fn default() -> Self {
        Self::new()
    }
}

impl AgenticView {
    pub fn new() -> Self {
        Self {
            snap: ViewSnapshot::default(),
            icon_font: None,
            composer: Field::default(),
            filter: Field::default(),
            focus: None,
            hover: None,
            pressed: None,
            pointer: None,
            interactions: Vec::new(),
            fleet_width: DEFAULT_FLEET_W,
            fleet_reveal: 1.0,
            fleet_click: None,
            composer_max_height: COMPOSER_MAX_H,
            composer_manual_height: None,
            drag: None,
            rename: None,
            menu_target: Cell::new(None),
            message_regions: RefCell::new(Vec::new()),
            picker_open: false,
            history_open: false,
            systems_popover_open: false,
            open_menu: None,
            expanded_changes: HashSet::new(),
            expanded_tools: HashSet::new(),
            transcript: RefCell::new(Vec::new()),
            anim_time: 0.0,
            folded: Vec::new(),
            scroll: Cell::new(0.0),
            max_scroll: Cell::new(0.0),
            body_scroll_bounds: Cell::new(Rect::ZERO),
            fleet_scroll: Cell::new(0.0),
            scroll_ease: horizon_ui::motion::ScrollEase::new(),
            fleet_ease: horizon_ui::motion::ScrollEase::new(),
            hits: RefCell::new(Vec::new()),
            merged_paths: RefCell::new(Vec::new()),
            stick: true,
            last_messages: 0,
            events: Vec::new(),
            turns: turns::TurnsRibbon::default(),
        }
    }

    /// Draws a Codicon glyph when the icon font is attached; returns `true` when drawn.
    fn draw_codicon(
        &self,
        ctx: &mut Paint<'_>,
        name: &str,
        pos: Vec2,
        px: f32,
        color: Color,
    ) -> bool {
        if let (Some(font), Some(ch)) =
            (self.icon_font.as_ref(), crate::theme::Theme::codicon(name))
        {
            let mut buf = [0u8; 4];
            let s = ch.encode_utf8(&mut buf);
            ctx.canvas.text(font, s, pos, px, color);
            return true;
        }
        false
    }

    /// Draws a Codicon glyph optically centred inside `rect`.
    fn draw_codicon_centered(
        &self,
        ctx: &mut Paint<'_>,
        name: &str,
        rect: Rect,
        px: f32,
        color: Color,
    ) -> bool {
        if let (Some(font), Some(ch)) =
            (self.icon_font.as_ref(), crate::theme::Theme::codicon(name))
        {
            let mut buf = [0u8; 4];
            let s = ch.encode_utf8(&mut buf);
            let mw = font.measure(s, px).x;
            let pos = Vec2::new(
                (rect.x + (rect.width - mw) * 0.5).round(),
                (rect.y + (rect.height - font.line_height(px)) * 0.5).round(),
            );
            ctx.canvas.text(font, s, pos, px, color);
            return true;
        }
        false
    }

    /// Gives the view the Codicon font so toolbar buttons and telemetry draw crisp icons.
    pub fn set_icon_font(&mut self, font: Font) {
        self.icon_font = Some(font);
    }

    /// Hands over what to draw. A transcript that grew stays at the bottom while it is there.
    pub fn set_snapshot(&mut self, snap: ViewSnapshot) {
        if snap.stage == Stage::Chat && snap.messages.len() != self.last_messages && self.stick {
            self.scroll.set(f32::MAX);
        }
        let different_chat = snap.selected_chat != self.snap.selected_chat;
        if different_chat
            || snap.messages.len() < self.last_messages
            || snap.stage != self.snap.stage
        {
            self.transcript.borrow_mut().clear();
            self.expanded_tools.clear();
        }
        if snap.stage != self.snap.stage || different_chat {
            self.message_regions.borrow_mut().clear();
            self.scroll
                .set(if different_chat && snap.stage == Stage::Chat {
                    f32::MAX
                } else {
                    0.0
                });
            self.max_scroll.set(0.0);
            self.scroll_ease.stop();
        }
        self.last_messages = snap.messages.len();
        self.snap = snap;
    }

    pub fn take_events(&mut self) -> Vec<AgenticEvent> {
        std::mem::take(&mut self.events)
    }

    /// Puts text in the composer (a starter card, `@file`), and the keyboard in it.
    pub fn set_composer_text(&mut self, text: &str) {
        self.composer.text = text.to_owned();
        self.composer.set_caret(text.len(), false);
        self.composer_manual_height = None;
        self.focus = Some(Focus::Composer);
    }

    pub fn composer_text(&self) -> &str {
        &self.composer.text
    }

    pub fn focus_composer(&mut self) {
        self.focus = Some(Focus::Composer);
    }

    pub fn clear_filter(&mut self) {
        self.filter = Field::default();
    }

    pub fn paste_composer(&mut self, text: &str) {
        self.composer.insert(text, true);
        self.composer_manual_height = None;
        self.focus_composer();
    }

    fn composer_lines(&self, font: &Font, width: f32) -> Vec<Range<usize>> {
        let mut offset = 0;
        let mut lines = Vec::new();
        for logical in self.composer.text.split('\n') {
            if logical.is_empty() {
                lines.push(offset..offset);
            } else {
                lines.extend(
                    font.wrap(logical, FONT_PX, width.max(1.0))
                        .into_iter()
                        .map(|line| offset + line.start..offset + line.end),
                );
            }
            offset += logical.len() + 1;
        }
        if lines.is_empty() {
            lines.push(0..0);
        }
        lines
    }

    fn fleet_width_limit(&self, bounds: Rect) -> f32 {
        (bounds.width - MIN_STAGE_W).clamp(MIN_FLEET_W, MAX_FLEET_W)
    }

    fn fleet_width(&self, bounds: Rect) -> f32 {
        self.fleet_width.min(self.fleet_width_limit(bounds)) * self.fleet_reveal
    }

    fn fleet_grip(&self, bounds: Rect) -> Rect {
        let width = self.fleet_width(bounds);
        if width < MIN_FLEET_W * 0.5 {
            return Rect::ZERO;
        }
        Rect::new(bounds.x + width - 4.0, bounds.y, 8.0, bounds.height)
    }

    fn pill_labels(&self) -> [String; 3] {
        [
            self.snap.model_label.clone(),
            format!("Effort: {}", self.snap.effort_label),
            format!(
                "Access: {}",
                if self.snap.mode_value == PermissionMode::Bypass {
                    "Full"
                } else {
                    self.snap.mode_label.as_str()
                }
            ),
        ]
    }

    fn fleet_list(&self, bounds: Rect) -> Rect {
        Rect::new(
            bounds.x,
            bounds.y + FLEET_LIST_TOP,
            self.fleet_width(bounds),
            (bounds.height - FLEET_LIST_TOP - FLEET_LIST_BOTTOM).max(0.0),
        )
    }

    fn fleet_max_scroll(&self, list: Rect) -> f32 {
        (self.snap.chats.len() as f32 * CHAT_ROW_H - list.height).max(0.0)
    }

    fn frame(&self, font: &Font, bounds: Rect) -> Frame {
        let fleet_w = self.fleet_width(bounds);
        let fleet = Rect::new(bounds.x, bounds.y, fleet_w, bounds.height);
        let stage = Rect::new(
            bounds.x + fleet_w,
            bounds.y,
            bounds.width - fleet_w,
            bounds.height,
        );
        let col_w = (stage.width - 2.0 * PAD).clamp(0.0, STAGE_MAX_W);
        let column = Rect::new(
            stage.x + (stage.width - col_w) * 0.5,
            stage.y,
            col_w,
            stage.height,
        );

        let mut hits: Vec<(Rect, Hit)> = Vec::new();

        if fleet_w < 152.0 {
            hits.push((
                Rect::new(stage.x + 6.0, stage.y + 14.0, 24.0, 24.0),
                Hit::FleetToggle,
            ));
        }
        // the fleet
        if fleet_w >= 96.0 {
            let hdr_h = horizon_ui::theme::ThemeMetrics::PANE_HEADER_H;
            let show_actions = fleet_w >= 152.0;
            if show_actions {
                let by = fleet.y + (hdr_h - 28.0) * 0.5;
                hits.push((
                    Rect::new(fleet.x + fleet.width - 96.0, by, 28.0, 28.0),
                    Hit::SystemsHeader,
                ));
                hits.push((
                    Rect::new(fleet.x + fleet.width - 66.0, by, 28.0, 28.0),
                    Hit::FleetToggle,
                ));
                hits.push((
                    Rect::new(fleet.x + fleet.width - 36.0, by, 28.0, 28.0),
                    Hit::FleetPlus,
                ));
            }
            let filter = Rect::new(fleet.x + PAD, fleet.y + 62.0, fleet.width - 2.0 * PAD, 28.0);
            hits.push((filter, Hit::Filter));
            if !self.filter.text.is_empty() {
                hits.push((
                    Rect::new(filter.right() - 25.0, filter.y + 2.0, 23.0, 24.0),
                    Hit::ClearFilter,
                ));
            }
            // Thread list now gets the full sidebar height (Provider Health moved to Systems popover).
            let list = self.fleet_list(bounds);
            let list_top = list.y;
            if self.snap.chats.is_empty() {
                let button = Rect::new(
                    fleet.x + PAD,
                    list_top + 56.0,
                    fleet.width - 2.0 * PAD,
                    30.0,
                );
                hits.push((button, Hit::NewChat));
                hits.push((
                    Rect::new(
                        fleet.x + PAD,
                        button.y + 38.0,
                        fleet.width - 2.0 * PAD,
                        24.0,
                    ),
                    Hit::SystemsLink,
                ));
            } else {
                let mut y = list_top - self.fleet_scroll.get();
                for chat in &self.snap.chats {
                    if y + CHAT_ROW_H >= list_top && y <= list.bottom() {
                        if let Some(row) =
                            Rect::new(fleet.x, y, fleet.width, CHAT_ROW_H).intersection(list)
                        {
                            hits.push((row, Hit::Chat(chat.id)));
                        }
                        if let Some(close) =
                            Rect::new(fleet.right() - 30.0, y + 17.0, 18.0, 18.0).intersection(list)
                        {
                            hits.push((close, Hit::CloseChat(chat.id)));
                        }
                    }
                    y += CHAT_ROW_H;
                }
            }
        }

        // Keep header controls in the header as the fleet consumes more of the window.
        let history = Rect::new(
            (stage.right() - 42.0).max(stage.x),
            stage.y + 10.0,
            30.0,
            30.0,
        );
        let tabs_x = column
            .x
            .max(stage.x + if fleet_w < 152.0 { 38.0 } else { PAD });
        let tab_space = (history.x - tabs_x - 8.0).max(0.0);
        let tab_label_font = font.semibold();
        let preferred_tabs = Stage::ALL.map(|tab| {
            let label = tab_label_font.measure(tab.label(), SMALL_PX + 1.0).x;
            let shortcut = font.measure(tab.shortcut(), SMALL_PX - 1.0).x;
            49.0 + label + shortcut
        });
        let compact_tabs = preferred_tabs.iter().sum::<f32>() + 18.0 > tab_space;
        let mut x = tabs_x;
        for (stage_tab, preferred) in Stage::ALL.into_iter().zip(preferred_tabs) {
            let width = if compact_tabs {
                (tab_space / Stage::ALL.len() as f32 - 3.0).max(0.0)
            } else {
                preferred
            };
            hits.push((
                Rect::new(x, stage.y + 10.0, width, 30.0),
                Hit::Tab(stage_tab),
            ));
            x += width + if compact_tabs { 3.0 } else { 6.0 };
        }
        let picker = Rect::new(column.x, stage.y + 52.0, 130.0, 26.0);
        hits.push((picker, Hit::ProviderPicker));
        hits.push((history, Hit::History));

        let composer_lines = self.composer_lines(font, column.width - 32.0);
        let natural_height =
            COMPOSER_MIN_H + composer_lines.len().saturating_sub(1) as f32 * LINE_H;
        let composer_height = self
            .composer_manual_height
            .unwrap_or(natural_height.min(self.composer_max_height))
            .min((stage.height - 132.0).max(COMPOSER_MIN_H));
        let composer = Rect::new(
            column.x,
            stage.bottom() - composer_height - 8.0,
            column.width,
            composer_height,
        );
        let toolbar_y = composer.bottom() - 34.0;
        let composer_input = Rect::new(
            composer.x + 16.0,
            composer.y + 10.0,
            (composer.width - 32.0).max(0.0),
            (toolbar_y - composer.y - 12.0).max(0.0),
        );
        hits.push((composer_input, Hit::Composer));
        let compact_toolbar = composer.width < 445.0;
        let icon_step = if compact_toolbar { 24.0 } else { 32.0 };
        for (i, hit) in [Hit::Attach, Hit::AttachContext, Hit::Settings]
            .into_iter()
            .enumerate()
        {
            hits.push((
                Rect::new(
                    composer.x + 10.0 + i as f32 * icon_step,
                    toolbar_y,
                    24.0,
                    26.0,
                ),
                hit,
            ));
        }
        let send = Rect::new(composer.right() - 42.0, toolbar_y - 2.0, 32.0, 32.0);
        let mut px = composer.x + 14.0 + 3.0 * icon_step;
        let pill_labels = self.pill_labels();
        let ideal = pill_labels
            .each_ref()
            .map(|label| 36.0 + font.measure(label, SMALL_PX + 1.0).x);
        let available = (send.x - px - 12.0).max(0.0);
        let mode_width = ideal[2].min(available * 0.38);
        let effort_width = ideal[1].min(available * 0.38);
        let widths = [
            ideal[0].min(available - mode_width - effort_width),
            effort_width,
            mode_width,
        ];
        let mut pill_rects = [Rect::ZERO; 3];
        for (idx, (hit, width)) in [Hit::ModelPill, Hit::EffortPill, Hit::ModePill]
            .into_iter()
            .zip(widths)
            .enumerate()
        {
            let r = Rect::new(px, toolbar_y, width, 26.0);
            pill_rects[idx] = r;
            hits.push((r, hit));
            px += width + 4.0;
        }
        hits.push((send, Hit::Send));
        hits.push((
            Rect::new(
                composer.x + 8.0,
                composer.y - 3.0,
                (composer.width - 16.0).max(0.0),
                6.0,
            ),
            Hit::ComposerGrip,
        ));
        hits.push((self.fleet_grip(bounds), Hit::FleetGrip));

        let status_row = Rect::new(column.x, stage.y + 82.0, column.width, STATUS_ROW_H);
        let content_top = status_row.bottom() + 4.0;
        let content = Rect::new(
            column.x,
            content_top,
            column.width,
            (composer.y - content_top - 8.0).max(0.0),
        );

        // the provider list when it is open sits over the content
        if self.picker_open {
            for i in 0..self.snap.providers.len() {
                hits.push((
                    Rect::new(picker.x, picker.y + 28.0 + i as f32 * 26.0, 230.0, 26.0),
                    Hit::ProviderOption(i),
                ));
            }
        }

        Frame {
            fleet,
            stage,
            column,
            tabs_y: stage.y + 10.0,
            picker,
            history,
            status_row,
            content,
            composer,
            composer_input,
            composer_lines,
            toolbar_y,
            compact_tabs,
            pill_rects,
            hits,
        }
    }

    fn composer_visible_lines(&self, frame: &Frame) -> (usize, usize, usize) {
        let caret_line = frame
            .composer_lines
            .iter()
            .rposition(|line| line.start <= self.composer.caret)
            .unwrap_or(0);
        let visible = (frame.composer_input.height / LINE_H).floor().max(1.0) as usize;
        let first = caret_line.saturating_sub(visible - 1);
        (
            first,
            (first + visible).min(frame.composer_lines.len()),
            caret_line,
        )
    }

    fn composer_caret_at(&self, frame: &Frame, font: &Font, point: Vec2) -> usize {
        let (first, end, _) = self.composer_visible_lines(frame);
        let row = ((point.y - frame.composer_input.y) / LINE_H)
            .floor()
            .max(0.0) as usize;
        let line = &frame.composer_lines[(first + row).min(end - 1)];
        let x = point.x - frame.composer_input.x;
        line.start + font.index_at_x(&self.composer.text[line.clone()], x, FONT_PX)
    }

    fn interaction_key(hit: Hit) -> Hit {
        match hit {
            Hit::CloseChat(id) => Hit::Chat(id),
            other => other,
        }
    }

    fn interaction(&self, hit: Hit) -> f32 {
        self.interactions
            .iter()
            .find(|motion| motion.hit == hit)
            .map_or(0.0, |motion| 0.6 * motion.hover + 0.4 * motion.press)
    }

    fn step_interactions(&mut self, ctx: &mut EventCtx, dt: f32) {
        let hovered = self.hover.map(Self::interaction_key);
        let pressed = self.pressed.map(Self::interaction_key);
        for hit in [hovered, pressed].into_iter().flatten() {
            if !self.interactions.iter().any(|motion| motion.hit == hit) {
                self.interactions.push(Interaction {
                    hit,
                    hover: 0.0,
                    press: 0.0,
                });
            }
        }
        let speed = horizon_ui::Appearance::motion_speed();
        let amount = if speed > 0.0 {
            1.0 - (-32.0 * dt.max(0.0) * speed).exp()
        } else {
            1.0
        };
        let mut moving = false;
        let mut changed = false;
        self.interactions.retain_mut(|motion| {
            for (value, target) in [
                (
                    &mut motion.hover,
                    if hovered == Some(motion.hit) {
                        1.0
                    } else {
                        0.0
                    },
                ),
                (
                    &mut motion.press,
                    if pressed == Some(motion.hit) {
                        1.0
                    } else {
                        0.0
                    },
                ),
            ] {
                let before = *value;
                *value += (target - *value) * amount;
                if (*value - target).abs() <= 0.01 {
                    *value = target;
                }
                changed |= *value != before;
                moving |= *value != target;
            }
            motion.hover != 0.0
                || motion.press != 0.0
                || hovered == Some(motion.hit)
                || pressed == Some(motion.hit)
        });
        if changed {
            ctx.redraw();
        }
        if moving {
            ctx.request_smooth();
        }
    }

    fn hit_at(&self, point: Vec2) -> Option<Hit> {
        // regions pushed last are drawn last (the open picker, the composer's buttons), so they win
        self.hits
            .borrow()
            .iter()
            .rev()
            .find(|(r, _)| r.contains(point))
            .map(|(_, h)| *h)
    }

    fn start_chat_with(&mut self, text: String) {
        let text = text.trim().to_owned();
        if !text.is_empty() {
            self.events.push(AgenticEvent::Send(text));
            self.stick = true;
            self.scroll.set(f32::MAX);
        }
    }

    fn press(&mut self, hit: Hit, ctx: &mut EventCtx) {
        match hit {
            Hit::NewChat | Hit::FleetPlus => self.events.push(AgenticEvent::NewChat),
            Hit::SystemsLink => self.events.push(AgenticEvent::AgentSystems),
            Hit::FleetToggle => {
                if self.snap.fleet_visible && self.focus == Some(Focus::Filter) {
                    self.focus_composer();
                }
                self.events.push(AgenticEvent::ToggleFleet);
                ctx.request_smooth();
            }
            Hit::ClearFilter => {
                self.clear_filter();
                self.events.push(AgenticEvent::Filter(String::new()));
                self.focus = Some(Focus::Filter);
            }
            Hit::RenameSave => self.finish_rename(true),
            Hit::RenameCancel => self.finish_rename(false),
            Hit::FleetGrip | Hit::ComposerGrip | Hit::RenameInput => {}
            Hit::Filter => self.focus = Some(Focus::Filter),
            Hit::Chat(id) => self.events.push(AgenticEvent::SelectChat(id)),
            Hit::CloseChat(id) => self.events.push(AgenticEvent::CloseChat(id)),
            Hit::ProviderRow(i) => {
                if let Some(p) = self.snap.providers.get(i) {
                    let kind = p.kind;
                    if let Some(at) = self.folded.iter().position(|k| *k == kind) {
                        self.folded.remove(at);
                    } else {
                        self.folded.push(kind);
                    }
                    self.events.push(AgenticEvent::ProviderDetail(kind));
                }
            }
            Hit::SystemsHeader => self.systems_popover_open = !self.systems_popover_open,
            Hit::Harness => {
                self.systems_popover_open = false;
                self.events.push(AgenticEvent::HarnessCalls);
            }
            Hit::AgentData => {
                self.systems_popover_open = false;
                self.events.push(AgenticEvent::AgentData);
            }
            Hit::Tab(stage) => self.events.push(AgenticEvent::Stage(stage)),
            Hit::ProviderPicker => {
                self.open_menu = None;
                self.picker_open = !self.picker_open;
            }
            Hit::ProviderOption(i) => {
                self.picker_open = false;
                if let Some(p) = self.snap.providers.get(i) {
                    self.events.push(AgenticEvent::PickProvider(p.kind));
                }
            }
            Hit::History => self.history_open = !self.history_open,
            Hit::RecentChat(id) => {
                self.history_open = false;
                self.events.push(AgenticEvent::SelectChat(id));
                self.events.push(AgenticEvent::Stage(Stage::Chat));
            }
            Hit::Starter(s) => {
                self.events.push(AgenticEvent::Starter(s));
                self.start_chat_with(s.prompt().to_owned());
            }
            Hit::Composer => self.focus = Some(Focus::Composer),
            Hit::Attach => self.events.push(AgenticEvent::AttachFile),
            Hit::AttachContext => self.events.push(AgenticEvent::AttachContext),
            Hit::Settings => self.events.push(AgenticEvent::OpenSettings),
            Hit::ModelPill => {
                self.picker_open = false;
                self.open_menu = if self.open_menu == Some(ComposerMenu::Model) {
                    None
                } else {
                    Some(ComposerMenu::Model)
                };
            }
            Hit::EffortPill => {
                self.picker_open = false;
                self.open_menu = if self.open_menu == Some(ComposerMenu::Effort) {
                    None
                } else {
                    Some(ComposerMenu::Effort)
                };
            }
            Hit::ModePill => {
                self.picker_open = false;
                self.open_menu = if self.open_menu == Some(ComposerMenu::Mode) {
                    None
                } else {
                    Some(ComposerMenu::Mode)
                };
            }
            Hit::MenuOption(menu, idx) => {
                self.open_menu = None;
                match menu {
                    ComposerMenu::Model => {
                        if let Some((val, _)) = self.snap.model_options.get(idx) {
                            self.events.push(AgenticEvent::PickModel(val.clone()));
                        }
                    }
                    ComposerMenu::Effort => self.events.push(AgenticEvent::PickEffort(idx)),
                    ComposerMenu::Mode => {
                        if let Some(mode) = PermissionMode::ALL.get(idx).copied() {
                            self.events.push(AgenticEvent::PickMode(mode));
                        }
                    }
                }
            }
            Hit::Send => {
                if self.snap.running {
                    self.events.push(AgenticEvent::Stop);
                } else {
                    let text = self.composer.take();
                    self.composer_manual_height = None;
                    self.start_chat_with(text);
                }
            }
            Hit::Retry => self.events.push(AgenticEvent::Retry),
            Hit::CopyLast => {
                self.events.push(AgenticEvent::CopyLast);
            }
            Hit::CopyCode(index, block) => {
                if let Some(code) = self.code_at(index, block) {
                    ctx.copy_text(code);
                }
            }
            Hit::CopyMessage(index) => {
                if let Some(message) = self.snap.messages.get(index) {
                    ctx.copy_text(message.text.clone());
                }
            }
            Hit::OpenChangesStage => {
                self.events.push(AgenticEvent::Stage(Stage::Changes));
            }
            Hit::ToggleTool(idx) => {
                if !self.expanded_tools.remove(&idx) {
                    self.expanded_tools.insert(idx);
                }
            }
            Hit::OpenChange(i) => {
                if let Some(path) = self.merged_paths.borrow().get(i).cloned() {
                    self.events.push(AgenticEvent::OpenFile(path));
                }
            }
            Hit::AcceptChange(i) => {
                if let Some(path) = self.merged_paths.borrow().get(i).cloned() {
                    self.events.push(AgenticEvent::AcceptChange(path));
                }
            }
            Hit::RejectChange(i) => {
                if let Some(path) = self.merged_paths.borrow().get(i).cloned() {
                    self.events.push(AgenticEvent::RejectChange(path));
                }
            }
            Hit::ToggleChangeExpand(i) => {
                if let Some(path) = self.merged_paths.borrow().get(i).cloned() {
                    if !self.expanded_changes.remove(&path) {
                        self.expanded_changes.insert(path);
                    }
                }
            }
            Hit::InboxRow(id) => {
                self.events.push(AgenticEvent::SelectChat(id));
                self.events.push(AgenticEvent::Stage(Stage::Chat));
            }
            Hit::DismissDiagnostics => {
                self.events.push(AgenticEvent::DismissDiagnostics);
            }
        }
        ctx.redraw();
    }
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

fn format_tokens(n: u64) -> String {
    if n >= 1_000_000 {
        format!("{:.1}M", n as f64 / 1_000_000.0)
    } else if n >= 1_000 {
        format!("{:.0}k", n as f64 / 1_000.0)
    } else {
        n.to_string()
    }
}

fn text_at(ctx: &mut Paint<'_>, text: &str, x: f32, y: f32, px: f32, color: Color) {
    ctx.canvas.text(ctx.font, text, Vec2::new(x, y), px, color);
}

/// Semibold text: window and section titles, active tab labels.
fn text_semibold(ctx: &mut Paint<'_>, text: &str, x: f32, y: f32, px: f32, color: Color) {
    let font = ctx.font.semibold();
    ctx.canvas.text(&font, text, Vec2::new(x, y), px, color);
}

fn fit(font: &Font, text: &str, px: f32, width: f32) -> String {
    if font.measure(text, px).x <= width {
        return text.to_owned();
    }
    let mut out = String::new();
    for c in text.chars() {
        let candidate = format!("{out}{c}…");
        if font.measure(&candidate, px).x > width {
            break;
        }
        out.push(c);
    }
    out.push('…');
    out
}

fn chevron(ctx: &mut Paint<'_>, center: Vec2, open: bool, color: Color) {
    let points = if open {
        [
            center + Vec2::new(-3.5, -1.5),
            center + Vec2::new(0.0, 2.0),
            center + Vec2::new(3.5, -1.5),
        ]
    } else {
        [
            center + Vec2::new(-1.5, -3.5),
            center + Vec2::new(2.0, 0.0),
            center + Vec2::new(-1.5, 3.5),
        ]
    };
    ctx.canvas.stroke_polyline(&points, 1.4, color, false);
}

fn ring(ctx: &mut Paint<'_>, center: Vec2, radius: f32, color: Color) {
    ctx.canvas.stroke_rect(
        Rect::new(
            center.x - radius,
            center.y - radius,
            radius * 2.0,
            radius * 2.0,
        ),
        radius,
        1.3,
        color,
    );
}

fn badge_colors(kind: ProviderKind, theme: &Theme) -> (Color, Color) {
    match kind {
        ProviderKind::Local => (theme.success.with_alpha(0.20), theme.success),
        ProviderKind::Antigravity => (theme.accent.with_alpha(0.20), theme.accent),
        ProviderKind::ClaudeCode => (theme.warning().with_alpha(0.20), theme.warning()),
        ProviderKind::Codex => (theme.muted.with_alpha(0.20), theme.text),
    }
}

impl Widget for AgenticView {
    fn tick(&mut self, ctx: &mut EventCtx, dt: f32) {
        self.hover = if ctx.hovered || self.drag.is_some() {
            self.pointer.and_then(|point| self.hit_at(point))
        } else {
            None
        };
        self.step_interactions(ctx, dt);
        let fleet_target = if self.snap.fleet_visible { 1.0 } else { 0.0 };
        if self.fleet_reveal != fleet_target {
            let speed = horizon_ui::Appearance::motion_speed();
            let amount = if speed > 0.0 {
                1.0 - (-32.0 * dt.max(0.0) * speed).exp()
            } else {
                1.0
            };
            self.fleet_reveal += (fleet_target - self.fleet_reveal) * amount;
            if (fleet_target - self.fleet_reveal).abs() <= 0.012 {
                self.fleet_reveal = fleet_target;
            } else {
                ctx.request_smooth();
            }
            ctx.redraw();
        }
        if self.snap.running {
            self.anim_time = (self.anim_time + dt.max(0.0)) % 100.0;
            ctx.redraw();
        }
        if self.scroll_ease.needs_frame() || self.scroll_ease.goal.is_some() {
            let cur = self.scroll.get();
            let max = self.max_scroll.get();
            self.scroll_ease.clamp(max);
            self.scroll_ease.take_needs_frame();
            let next = self.scroll_ease.step(cur, dt, 1.0).clamp(0.0, max);
            if next != cur {
                self.scroll.set(next);
                if self.snap.stage == Stage::Chat {
                    self.stick = next >= max - 2.0;
                }
                ctx.redraw();
            }
            if self.scroll_ease.needs_frame() || self.scroll_ease.goal.is_some() {
                ctx.request_smooth();
            }
        }
        if self.fleet_ease.needs_frame() || self.fleet_ease.goal.is_some() {
            let cur = self.fleet_scroll.get();
            let max = self.fleet_max_scroll(self.fleet_list(ctx.bounds));
            self.fleet_ease.clamp(max);
            self.fleet_ease.take_needs_frame();
            let next = self.fleet_ease.step(cur, dt, 1.0).clamp(0.0, max);
            if next != cur {
                self.fleet_scroll.set(next);
                ctx.redraw();
            }
            if self.fleet_ease.needs_frame() || self.fleet_ease.goal.is_some() {
                ctx.request_smooth();
            }
        }
    }

    fn accepts_scroll(&self) -> bool {
        true
    }

    fn can_autoscroll_at(&self, bounds: Rect, point: Vec2) -> (bool, bool) {
        if self.rename.is_some() || self.snap.diagnostics.is_some() || self.history_open {
            return (false, false);
        }
        let list = self.fleet_list(bounds);
        let fleet = !list.is_empty() && list.contains(point) && self.fleet_max_scroll(list) > 0.0;
        let body = bounds.contains(point)
            && self.body_scroll_bounds.get().contains(point)
            && self.max_scroll.get() > 0.0;
        (false, fleet || body)
    }

    fn autoscroll_at(&mut self, bounds: Rect, anchor: Vec2, delta_px: Vec2) -> bool {
        let list = self.fleet_list(bounds);
        if !list.is_empty() && list.contains(anchor) {
            self.fleet_ease.stop();
            let previous = self.fleet_scroll.get();
            let next = (previous + delta_px.y).clamp(0.0, self.fleet_max_scroll(list));
            self.fleet_scroll.set(next);
            return next != previous;
        }
        if !bounds.contains(anchor) || !self.body_scroll_bounds.get().contains(anchor) {
            return false;
        }
        self.scroll_ease.stop();
        let max = self.max_scroll.get();
        let previous = self.scroll.get().min(max);
        let next = (previous + delta_px.y).clamp(0.0, max);
        self.scroll.set(next);
        if self.snap.stage == Stage::Chat {
            self.stick = next >= max - 2.0;
        }
        next != previous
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
            Some(Drag::Fleet { .. }) => return Some(Cursor::ResizeHorizontal),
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
        match self.hit_at(point) {
            Some(Hit::FleetGrip) => Some(Cursor::ResizeHorizontal),
            Some(Hit::ComposerGrip) => Some(Cursor::ResizeVertical),
            Some(Hit::Composer | Hit::Filter | Hit::RenameInput) => Some(Cursor::Text),
            Some(_) => Some(Cursor::Pointer),
            None => None,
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
        let bounds = ctx.bounds;
        let list = self.fleet_list(bounds);
        if !list.is_empty() {
            self.fleet_scroll
                .set(self.fleet_scroll.get().min(self.fleet_max_scroll(list)));
        }
        let frame = self.frame(ctx.font, bounds);
        self.body_scroll_bounds.set(frame.content);
        let theme = *ctx.theme;
        // the picker's options are drawn over the content, so they are pushed after it
        *self.hits.borrow_mut() = frame
            .hits
            .iter()
            .filter(|(_, h)| !matches!(h, Hit::ProviderOption(_)))
            .copied()
            .collect();
        self.message_regions.borrow_mut().clear();
        ctx.canvas.fill_rect(bounds, theme.background);
        let hovered = |hit: Hit| self.hover == Some(hit);

        // ------------------------------------------------------------------ the fleet
        if frame.fleet.width > 0.0 {
            ctx.canvas.fill_rect(frame.fleet, theme.surface);
        }
        if frame.fleet.width >= 96.0 {
            let f = frame.fleet;
            let hdr_h = horizon_ui::theme::ThemeMetrics::PANE_HEADER_H;
            let show_actions = f.width >= 152.0;
            // Unified 36 px PaneHeader: 15 px semibold elided title + 28×28 16 px-Codicon buttons + hairline.
            ctx.canvas.fill_rect(
                Rect::new(f.x, f.y + hdr_h - 1.0, f.width, 1.0),
                theme.hairline(),
            );
            let title_font = ctx.font.semibold();
            let title_limit = if show_actions {
                f.width - 14.0 - 102.0
            } else {
                f.width - 28.0
            };
            let shown_title = fit(&title_font, "Agents", 15.0, title_limit.max(0.0));
            ctx.canvas.text(
                &title_font,
                &shown_title,
                Vec2::new(
                    f.x + 14.0,
                    (f.y + (hdr_h - title_font.line_height(15.0)) * 0.5).round(),
                ),
                15.0,
                theme.text,
            );
            if show_actions {
                let by = f.y + (hdr_h - 28.0) * 0.5;
                let sys_btn = Rect::new(f.x + f.width - 96.0, by, 28.0, 28.0);
                if hovered(Hit::SystemsHeader) || self.systems_popover_open {
                    ctx.canvas.rounded_rect(
                        sys_btn,
                        6.0,
                        if self.systems_popover_open {
                            theme.accent_tint()
                        } else {
                            theme.hover
                        },
                    );
                }
                if !self.draw_codicon_centered(
                    ctx,
                    "pulse",
                    sys_btn,
                    16.0,
                    if self.systems_popover_open {
                        theme.accent_text()
                    } else {
                        theme.text_dim()
                    },
                ) {
                    ring(ctx, sys_btn.center(), 5.5, theme.text_dim());
                }
                let t = Rect::new(f.x + f.width - 66.0, by, 28.0, 28.0);
                if hovered(Hit::FleetToggle) {
                    ctx.canvas.rounded_rect(t, 6.0, theme.hover);
                }
                if !self.draw_codicon_centered(
                    ctx,
                    "layout-sidebar-left",
                    t,
                    16.0,
                    theme.text_dim(),
                ) {
                    ctx.canvas.stroke_rect(
                        Rect::new(t.x + 7.0, t.y + 8.0, 14.0, 12.0),
                        2.0,
                        1.2,
                        theme.text_dim(),
                    );
                    ctx.canvas.line(
                        Vec2::new(t.x + 12.0, t.y + 8.0),
                        Vec2::new(t.x + 12.0, t.y + 20.0),
                        1.2,
                        theme.text_dim(),
                    );
                }
                let p = Rect::new(f.x + f.width - 36.0, by, 28.0, 28.0);
                ctx.canvas.rounded_rect(
                    p,
                    6.0,
                    theme.hover.with_alpha(self.interaction(Hit::FleetPlus)),
                );
                if !self.draw_codicon_centered(ctx, "add", p, 16.0, theme.text) {
                    let c = p.center();
                    ctx.canvas.line(
                        c - Vec2::new(5.0, 0.0),
                        c + Vec2::new(5.0, 0.0),
                        1.4,
                        theme.text,
                    );
                    ctx.canvas.line(
                        c - Vec2::new(0.0, 5.0),
                        c + Vec2::new(0.0, 5.0),
                        1.4,
                        theme.text,
                    );
                }
            }
            text_at(
                ctx,
                &fit(ctx.font, &self.snap.summary, SMALL_PX, f.width - 2.0 * PAD),
                f.x + PAD,
                f.y + 42.0,
                SMALL_PX,
                theme.text_dim(),
            );

            // filter box
            let filter = Rect::new(f.x + PAD, f.y + 62.0, f.width - 2.0 * PAD, 28.0);
            ctx.canvas.rounded_rect(filter, 6.0, theme.sunken());
            ctx.canvas.stroke_rect(
                filter,
                6.0,
                1.0,
                if self.focus == Some(Focus::Filter) {
                    theme.accent
                } else {
                    theme.hairline()
                },
            );
            let clear = Rect::new(filter.right() - 25.0, filter.y + 2.0, 23.0, 24.0);
            let filter_text = Rect::new(
                filter.x + 10.0,
                filter.y,
                (filter.width - 37.0).max(0.0),
                filter.height,
            );
            let filter_focus =
                ctx.focused && self.focus == Some(Focus::Filter) && self.rename.is_none();
            let filter_scroll = if filter_focus {
                (ctx.font
                    .offset_of(&self.filter.text, self.filter.caret, FONT_PX)
                    - filter_text.width
                    + 2.0)
                    .max(0.0)
            } else {
                0.0
            };
            ctx.canvas.clipped(filter_text, |canvas| {
                let (text, ink) = if self.filter.text.is_empty() {
                    ("Filter chats", theme.text_faint())
                } else {
                    (self.filter.text.as_str(), theme.text)
                };
                let y = (filter.y + (filter.height - ctx.font.line_height(FONT_PX)) * 0.5).round();
                canvas.text(
                    ctx.font,
                    text,
                    Vec2::new(filter_text.x - filter_scroll, y),
                    FONT_PX,
                    ink,
                );
                if filter_focus {
                    let x = filter_text.x - filter_scroll
                        + ctx.font.offset_of(text, self.filter.caret, FONT_PX);
                    canvas.fill_rect(Rect::new(x, filter.y + 6.0, 1.5, 16.0), theme.accent);
                }
            });
            if !self.filter.text.is_empty() {
                let glow = self.interaction(Hit::ClearFilter);
                ctx.canvas
                    .rounded_rect(clear, 4.0, theme.hover.with_alpha(glow));
                if !self.draw_codicon_centered(ctx, "close", clear, 13.0, theme.muted) {
                    text_at(ctx, "×", clear.x + 6.0, clear.y + 3.0, FONT_PX, theme.muted);
                }
            }

            // the list, or what to do when there is none (full sidebar height!)
            let list_top = list.y;
            if self.snap.chats.is_empty() {
                let title = if self.snap.filter_active {
                    "No chat fits the filter"
                } else {
                    "No agents yet"
                };
                text_at(ctx, title, f.x + PAD, list_top, FONT_PX - 1.0, theme.text);
                if !self.snap.filter_active {
                    for (i, line) in wrap(
                        ctx.font,
                        "Start a chat in the middle, and any agents it spawns show up here under it.",
                        SMALL_PX,
                        f.width - 2.0 * PAD,
                    )
                    .iter()
                    .enumerate()
                    {
                        text_at(
                            ctx,
                            line,
                            f.x + PAD,
                            list_top + 18.0 + i as f32 * 12.5,
                            SMALL_PX,
                            theme.muted,
                        );
                    }
                }
                let button_rect = Rect::new(f.x + PAD, list_top + 56.0, f.width - 2.0 * PAD, 30.0);
                let accent_fg = on_accent_fg(&theme);
                ctx.canvas.rounded_rect(
                    button_rect,
                    6.0,
                    theme
                        .accent
                        .lerp(accent_fg, 0.22 * self.interaction(Hit::NewChat)),
                );
                let label = "+  New chat";
                let lw = ctx.font.measure(label, FONT_PX - 1.0).x;
                text_at(
                    ctx,
                    label,
                    (button_rect.x + (button_rect.width - lw) / 2.0).round(),
                    (button_rect.y
                        + (button_rect.height - ctx.font.line_height(FONT_PX - 1.0)) * 0.5)
                        .round(),
                    FONT_PX - 1.0,
                    accent_fg,
                );
                let link = Rect::new(f.x + PAD, button_rect.y + 38.0, f.width - 2.0 * PAD, 24.0);
                let lw = ctx.font.measure("Agent systems...", FONT_PX - 1.0).x;
                if hovered(Hit::SystemsLink) {
                    ctx.canvas.rounded_rect(link, 5.0, theme.hover);
                }
                text_at(
                    ctx,
                    "Agent systems...",
                    (link.x + (link.width - lw) / 2.0).round(),
                    (link.y + (link.height - ctx.font.line_height(FONT_PX - 1.0)) * 0.5).round(),
                    FONT_PX - 1.0,
                    theme.muted,
                );
            } else {
                let mut y = list_top - self.fleet_scroll.get();
                ctx.canvas.clipped(list, |c| {
                    for chat in &self.snap.chats {
                        let row = Rect::new(f.x + 6.0, y, f.width - 12.0, CHAT_ROW_H - 4.0);
                        y += CHAT_ROW_H;
                        if row.bottom() < list.y || row.y > list.bottom() {
                            continue;
                        }
                        if chat.selected {
                            c.rounded_rect(
                                row,
                                6.0,
                                theme.accent.with_alpha(if is_dark_theme(&theme) {
                                    0.18
                                } else {
                                    0.14
                                }),
                            );
                        }
                        let glow = self.interaction(Hit::Chat(chat.id));
                        if glow > 0.0 {
                            let ink = if chat.selected {
                                theme.accent
                            } else {
                                theme.hover
                            };
                            c.rounded_rect(
                                row,
                                6.0,
                                ink.with_alpha(glow * if chat.selected { 0.22 } else { 1.0 }),
                            );
                        }
                        let (bg, fg) = badge_colors(chat.provider, &theme);
                        let badge = Rect::new(row.x + 8.0, row.y + 8.0, 24.0, 16.0);
                        c.rounded_rect(badge, 3.0, bg);
                        let code = chat.provider.code();
                        let cw = ctx.font.measure(code, 10.0).x;
                        c.text(
                            ctx.font,
                            code,
                            Vec2::new(
                                (badge.x + (badge.width - cw) * 0.5).round(),
                                (badge.y + (badge.height - ctx.font.line_height(10.0)) * 0.5)
                                    .round(),
                            ),
                            10.0,
                            fg,
                        );
                        let title = fit(
                            ctx.font,
                            if chat.title.is_empty() {
                                "New chat"
                            } else {
                                &chat.title
                            },
                            FONT_PX,
                            row.width - 78.0,
                        );
                        c.text(
                            ctx.font,
                            &title,
                            Vec2::new(row.x + 38.0, row.y + 6.0),
                            FONT_PX,
                            theme.text,
                        );
                        let (word, status_color) = match chat.state {
                            ChatState::Working => ("working…", theme.accent),
                            ChatState::Waiting => ("needs you", theme.warning()),
                            ChatState::Failed => ("failed", theme.danger),
                            ChatState::Stopped => ("stopped", theme.muted),
                            ChatState::Done => ("done", theme.success),
                            ChatState::Idle => ("new", theme.muted),
                        };
                        c.circle(Vec2::new(row.x + 42.0, row.y + 32.0), 3.5, status_color);
                        c.text(
                            ctx.font,
                            word,
                            Vec2::new(row.x + 51.0, row.y + 25.0),
                            SMALL_PX,
                            status_color,
                        );
                        let over = matches!(
                            self.hover,
                            Some(Hit::Chat(id) | Hit::CloseChat(id)) if id == chat.id
                        );
                        if over {
                            let x = Rect::new(row.right() - 24.0, row.y + 14.0, 18.0, 18.0);
                            if self.hover == Some(Hit::CloseChat(chat.id)) {
                                c.rounded_rect(x, 4.0, theme.hover);
                            }
                            let mid = x.center();
                            c.line(
                                mid + Vec2::new(-3.5, -3.5),
                                mid + Vec2::new(3.5, 3.5),
                                1.3,
                                theme.muted,
                            );
                            c.line(
                                mid + Vec2::new(-3.5, 3.5),
                                mid + Vec2::new(3.5, -3.5),
                                1.3,
                                theme.muted,
                            );
                        } else if chat.unread > 0 {
                            c.circle(
                                Vec2::new(row.right() - 14.0, row.y + 24.0),
                                4.0,
                                theme.accent,
                            );
                        }
                    }
                });
            }
        }

        // The divider follows the stage edge throughout the reveal.
        if frame.fleet.width > 0.0 {
            let active = matches!(self.drag, Some(Drag::Fleet { .. })) || hovered(Hit::FleetGrip);
            let width = if active { 2.0 } else { 1.0 };
            ctx.canvas.fill_rect(
                Rect::new(
                    (frame.stage.x - width * 0.5).round(),
                    bounds.y,
                    width,
                    bounds.height,
                ),
                if active {
                    theme.accent
                } else {
                    theme.hairline()
                },
            );
        }

        // ------------------------------------------------------------------ the stage
        if frame.fleet.width < 152.0 {
            let t = Rect::new(frame.stage.x + 6.0, frame.stage.y + 14.0, 24.0, 24.0);
            if hovered(Hit::FleetToggle) {
                ctx.canvas.rounded_rect(t, 4.0, theme.hover);
            }
            ctx.canvas.stroke_rect(
                Rect::new(t.x + 5.0, t.y + 6.0, 14.0, 12.0),
                2.0,
                1.2,
                theme.muted,
            );
            ctx.canvas.line(
                Vec2::new(t.x + 10.0, t.y + 6.0),
                Vec2::new(t.x + 10.0, t.y + 18.0),
                1.2,
                theme.muted,
            );
        }
        // tabs
        let tab_band = frame
            .hits
            .iter()
            .filter_map(|(rect, hit)| matches!(hit, Hit::Tab(_)).then_some(*rect))
            .reduce(Rect::union)
            .unwrap_or(Rect::ZERO);
        if !tab_band.is_empty() {
            ctx.canvas.rounded_rect(
                Rect::new(
                    tab_band.x - 3.0,
                    frame.tabs_y - 2.0,
                    tab_band.width + 6.0,
                    34.0,
                ),
                8.0,
                theme.elevated.with_alpha(0.7),
            );
        }
        for stage_tab in Stage::ALL {
            let Some((rect, _)) = frame.hits.iter().find(|(_, h)| *h == Hit::Tab(stage_tab)) else {
                continue;
            };
            let active = self.snap.stage == stage_tab;
            if active {
                // Active stage tab pill derived from the active theme's accent.
                ctx.canvas
                    .rounded_rect(*rect, 6.0, theme.accent.with_alpha(0.18));
                ctx.canvas
                    .stroke_rect(*rect, 6.0, 1.0, theme.accent.with_alpha(0.50));
            }
            let glow = self.interaction(Hit::Tab(stage_tab));
            let hover_ink = if active {
                theme.accent.with_alpha(0.27 * glow)
            } else {
                theme.hover.with_alpha(glow)
            };
            ctx.canvas.rounded_rect(*rect, 6.0, hover_ink);
            if frame.compact_tabs {
                let label = fit(
                    ctx.font,
                    stage_tab.label(),
                    SMALL_PX + 1.0,
                    (rect.width - 6.0).max(0.0),
                );
                let width = ctx.font.measure(&label, SMALL_PX + 1.0).x;
                text_at(
                    ctx,
                    &label,
                    rect.x + (rect.width - width) * 0.5,
                    rect.y + 7.0,
                    SMALL_PX + 1.0,
                    if active {
                        theme.accent_text()
                    } else {
                        theme.text
                    },
                );
                continue;
            }
            let tab_icon = match stage_tab {
                Stage::Chat => "comment-discussion",
                Stage::Inbox => "inbox",
                Stage::Changes => "diff",
                Stage::Plan => "checklist",
            };
            let icon_color = if active { theme.accent } else { theme.muted };
            let icon_box = Rect::new(rect.x + 10.0, rect.y, 13.0, rect.height);
            if !self.draw_codicon_centered(ctx, tab_icon, icon_box, 13.0, icon_color) {
                ctx.canvas.stroke_rect(
                    Rect::new(
                        (icon_box.x + 1.0).round(),
                        (rect.y + (rect.height - 11.0) * 0.5).round(),
                        11.0,
                        11.0,
                    ),
                    2.0,
                    1.1,
                    icon_color,
                );
            }
            let label_color = if active { theme.text } else { theme.muted };
            let label_x = (icon_box.right() + 6.0).round();
            let label_px = SMALL_PX + 1.0;
            let key_px = SMALL_PX - 1.0;
            let lw = if active {
                let sf = ctx.font.semibold();
                text_semibold(
                    ctx,
                    stage_tab.label(),
                    label_x,
                    (rect.y + (rect.height - sf.line_height(label_px)) * 0.5).round(),
                    label_px,
                    label_color,
                );
                sf.measure(stage_tab.label(), label_px).x
            } else {
                text_at(
                    ctx,
                    stage_tab.label(),
                    label_x,
                    (rect.y + (rect.height - ctx.font.line_height(label_px)) * 0.5).round(),
                    label_px,
                    label_color,
                );
                ctx.font.measure(stage_tab.label(), label_px).x
            };
            text_at(
                ctx,
                stage_tab.shortcut(),
                (label_x + lw + 8.0).round(),
                (rect.y + (rect.height - ctx.font.line_height(key_px)) * 0.5).round(),
                key_px,
                theme.muted.with_alpha(0.7),
            );
        }

        // provider picker and history
        let pk = frame.picker;
        if hovered(Hit::ProviderPicker) || self.picker_open {
            ctx.canvas.rounded_rect(pk, 5.0, theme.hover);
        }
        ring(ctx, Vec2::new(pk.x + 13.0, pk.y + 13.0), 5.0, theme.text);
        ctx.canvas
            .circle(Vec2::new(pk.x + 13.0, pk.y + 13.0), 1.6, theme.text);
        let short = match self.snap.provider {
            ProviderKind::Local => "Local",
            other => other.title(),
        };
        text_at(
            ctx,
            short,
            pk.x + 28.0,
            pk.y + 5.0,
            FONT_PX - 1.0,
            theme.text,
        );
        let sw = ctx.font.measure(short, FONT_PX - 1.0).x;
        chevron(
            ctx,
            Vec2::new(pk.x + 28.0 + sw + 12.0, pk.y + 13.0),
            true,
            theme.muted,
        );
        let hist = frame.history;
        ctx.canvas.rounded_rect(
            hist,
            6.0,
            if self.history_open {
                theme.hover
            } else {
                theme.hover.with_alpha(self.interaction(Hit::History))
            },
        );
        if !self.draw_codicon_centered(ctx, "history", hist, 16.0, theme.muted) {
            let center = hist.center();
            ring(ctx, center, 6.0, theme.muted);
            ctx.canvas.stroke_polyline(
                &[
                    center - Vec2::new(0.0, 4.0),
                    center,
                    center + Vec2::new(3.0, 2.0),
                ],
                1.2,
                theme.muted,
                false,
            );
        }

        // Dedicated 28 px status header row (clipped so scrolled messages never overdraw it).
        let status_row = frame.status_row;
        ctx.canvas.fill_rect(status_row, theme.background);
        ctx.canvas.fill_rect(
            Rect::new(
                frame.stage.x,
                status_row.bottom() - 1.0,
                frame.stage.width,
                1.0,
            ),
            theme.hairline(),
        );
        let status_color = if self.snap.status_is_error {
            theme.danger
        } else {
            theme.muted
        };
        ctx.canvas.clipped(status_row, |c| {
            let shown = fit(
                ctx.font,
                &self.snap.status_line,
                SMALL_PX,
                (status_row.width - 12.0).max(40.0),
            );
            c.text(
                ctx.font,
                &shown,
                Vec2::new(
                    status_row.x + 4.0,
                    (status_row.y + (status_row.height - ctx.font.line_height(SMALL_PX)) * 0.5)
                        .round(),
                ),
                SMALL_PX,
                status_color,
            );
        });

        // content (strictly below status_row.bottom())
        self.paint_content(ctx, frame.content);
        self.hits.borrow_mut().extend(
            frame
                .hits
                .iter()
                .filter(|(_, h)| matches!(h, Hit::ProviderOption(_)))
                .copied(),
        );

        // composer
        let c = frame.composer;
        ctx.canvas.rounded_rect(c, 8.0, theme.elevated);
        let composer_focused =
            ctx.focused && self.focus == Some(Focus::Composer) && self.rename.is_none();
        ctx.canvas.stroke_rect(
            c,
            8.0,
            if composer_focused { 1.5 } else { 1.0 },
            if composer_focused {
                theme.accent
            } else {
                theme.hairline_strong()
            },
        );
        if hovered(Hit::ComposerGrip) || matches!(self.drag, Some(Drag::ComposerHeight { .. })) {
            ctx.canvas.rounded_rect(
                Rect::new(c.center().x - 16.0, c.y - 1.0, 32.0, 2.0),
                1.0,
                theme.accent,
            );
        }
        self.paint_composer_text(ctx, &frame, composer_focused);
        let row_y = frame.toolbar_y;
        for hit in [Hit::Attach, Hit::AttachContext, Hit::Settings] {
            let Some((r, _)) = frame.hits.iter().find(|(_, h)| *h == hit).copied() else {
                continue;
            };
            ctx.canvas
                .rounded_rect(r, 5.0, theme.hover.with_alpha(self.interaction(hit)));
            let icon_drawn = match hit {
                Hit::Attach => {
                    self.draw_codicon_centered(ctx, "file-add", r, 14.0, theme.muted)
                        || self.draw_codicon_centered(ctx, "attach", r, 14.0, theme.muted)
                }
                Hit::AttachContext => {
                    self.draw_codicon_centered(ctx, "file-code", r, 14.0, theme.muted)
                }
                _ => self.draw_codicon_centered(ctx, "settings-gear", r, 14.0, theme.muted),
            };
            if !icon_drawn {
                match hit {
                    Hit::Attach => {
                        ctx.canvas.stroke_rect(
                            Rect::new(r.x + 7.0, r.y + 6.0, 10.0, 13.0),
                            2.0,
                            1.1,
                            theme.muted,
                        );
                    }
                    Hit::AttachContext => {
                        ctx.canvas.stroke_rect(
                            Rect::new(r.x + 6.0, r.y + 6.0, 12.0, 13.0),
                            2.0,
                            1.1,
                            theme.muted,
                        );
                        ctx.canvas.line(
                            Vec2::new(r.x + 9.0, r.y + 12.0),
                            Vec2::new(r.x + 15.0, r.y + 12.0),
                            1.1,
                            theme.muted,
                        );
                    }
                    _ => {
                        ring(ctx, Vec2::new(r.x + 12.0, r.y + 13.0), 6.0, theme.muted);
                        ctx.canvas
                            .circle(Vec2::new(r.x + 12.0, r.y + 13.0), 1.8, theme.muted);
                    }
                }
            }
        }
        for ((hit, label), r) in [Hit::ModelPill, Hit::EffortPill, Hit::ModePill]
            .into_iter()
            .zip(self.pill_labels())
            .zip(frame.pill_rects)
        {
            if r.is_empty() {
                continue;
            }
            ctx.canvas
                .rounded_rect(r, 6.0, theme.hover.with_alpha(self.interaction(hit)));
            let pill_icon = match hit {
                Hit::ModelPill => "sparkle",
                Hit::EffortPill => "lightbulb",
                _ => "shield",
            };
            let show_icon = r.width >= 86.0;
            let icon_box = Rect::new(r.x + 8.0, r.y, 13.0, r.height);
            if show_icon
                && !self.draw_codicon_centered(ctx, pill_icon, icon_box, 13.0, theme.text)
                && !self.draw_codicon_centered(ctx, "sparkle", icon_box, 13.0, theme.text)
            {
                ctx.canvas.stroke_rect(
                    Rect::new(
                        (icon_box.x + 1.0).round(),
                        (r.y + (r.height - 10.0) * 0.5).round(),
                        10.0,
                        10.0,
                    ),
                    if hit == Hit::EffortPill { 5.0 } else { 2.0 },
                    1.1,
                    theme.text,
                );
            }
            let pill_px = SMALL_PX + 1.0;
            let x = if show_icon {
                icon_box.right() + 6.0
            } else {
                r.x + 5.0
            };
            let label = fit(ctx.font, &label, pill_px, (r.right() - x - 4.0).max(0.0));
            text_at(
                ctx,
                &label,
                x.round(),
                (r.y + (r.height - ctx.font.line_height(pill_px)) * 0.5).round(),
                pill_px,
                theme.text,
            );
        }
        let send = Rect::new(c.right() - 42.0, row_y - 2.0, 32.0, 32.0);
        let sendable = self.snap.running || !self.composer.text.trim().is_empty();
        let accent_fg = on_accent_fg(&theme);
        ctx.canvas.rounded_rect(
            send,
            6.0,
            if sendable {
                theme
                    .accent
                    .lerp(theme.accent_text(), self.interaction(Hit::Send) * 0.28)
            } else {
                theme.surface
            },
        );
        let ink = if sendable { accent_fg } else { theme.muted };
        let mid = Vec2::new(send.x + 16.0, send.y + 16.0);
        if self.snap.running {
            if !self.draw_codicon_centered(ctx, "debug-stop", send, 14.0, ink) {
                ctx.canvas
                    .rounded_rect(Rect::new(mid.x - 5.0, mid.y - 5.0, 10.0, 10.0), 1.5, ink);
            }
        } else if !self.draw_codicon_centered(ctx, "arrow-up", send, 14.0, ink) {
            ctx.canvas.line(
                mid + Vec2::new(0.0, 6.0),
                mid + Vec2::new(0.0, -6.0),
                1.6,
                ink,
            );
            ctx.canvas.stroke_polyline(
                &[
                    mid + Vec2::new(-5.0, -1.0),
                    mid + Vec2::new(0.0, -6.0),
                    mid + Vec2::new(5.0, -1.0),
                ],
                1.6,
                ink,
                false,
            );
        }

        // the provider list, over everything of the stage
        if self.picker_open {
            let list = Rect::new(
                pk.x,
                pk.y + 28.0,
                230.0,
                self.snap.providers.len() as f32 * 26.0 + 4.0,
            );
            ctx.canvas
                .shadow(list, 6.0, 12.0, subtle_shadow(&theme, 0.4));
            ctx.canvas.rounded_rect(list, 6.0, theme.elevated);
            ctx.canvas.stroke_rect(list, 6.0, 1.0, theme.border);
            for (i, p) in self.snap.providers.iter().enumerate() {
                let r = Rect::new(list.x, list.y + 2.0 + i as f32 * 26.0, list.width, 26.0);
                if self.hover == Some(Hit::ProviderOption(i)) {
                    ctx.canvas.rounded_rect(r, 5.0, theme.hover);
                }
                let (_, fg) = badge_colors(p.kind, &theme);
                text_at(ctx, p.kind.code(), r.x + 10.0, r.y + 7.0, 10.0, fg);
                text_at(
                    ctx,
                    p.kind.long_title(),
                    r.x + 36.0,
                    r.y + 5.0,
                    FONT_PX - 1.0,
                    if p.ready { theme.text } else { theme.muted },
                );
                if p.kind == self.snap.provider {
                    ctx.canvas.circle(
                        Vec2::new(r.x + r.width - 14.0, r.y + 13.0),
                        3.0,
                        theme.accent,
                    );
                }
            }
        }

        // Composer Model / Effort / Mode popover menus
        if let Some(menu) = self.open_menu {
            let (anchor, items, active_idx): (Rect, Vec<String>, usize) = match menu {
                ComposerMenu::Model => {
                    let active = self
                        .snap
                        .model_options
                        .iter()
                        .position(|(v, _)| *v == self.snap.model_value)
                        .unwrap_or(0);
                    let names = self
                        .snap
                        .model_options
                        .iter()
                        .map(|(_, label)| label.clone())
                        .collect();
                    (frame.pill_rects[0], names, active)
                }
                ComposerMenu::Effort => (
                    frame.pill_rects[1],
                    self.snap.effort_options.clone(),
                    self.snap.effort_index,
                ),
                ComposerMenu::Mode => {
                    let active = PermissionMode::ALL
                        .iter()
                        .position(|m| *m == self.snap.mode_value)
                        .unwrap_or(0);
                    (
                        frame.pill_rects[2],
                        PermissionMode::ALL
                            .iter()
                            .map(|m| m.label().to_owned())
                            .collect(),
                        active,
                    )
                }
            };
            let menu_w = 190.0_f32.max(anchor.width);
            let menu_h = items.len() as f32 * 28.0 + 8.0;
            let list = Rect::new(anchor.x, anchor.y - menu_h - 6.0, menu_w, menu_h);
            ctx.canvas
                .shadow(list, 8.0, 14.0, subtle_shadow(&theme, 0.4));
            ctx.canvas.rounded_rect(list, 8.0, theme.elevated);
            ctx.canvas.stroke_rect(list, 8.0, 1.0, theme.border);
            for (i, label) in items.iter().enumerate() {
                let r = Rect::new(
                    list.x + 4.0,
                    list.y + 4.0 + i as f32 * 28.0,
                    list.width - 8.0,
                    26.0,
                );
                let hit = Hit::MenuOption(menu, i);
                if self.hover == Some(hit) {
                    ctx.canvas.rounded_rect(r, 5.0, theme.hover);
                }
                text_at(
                    ctx,
                    label,
                    r.x + 10.0,
                    (r.y + (r.height - ctx.font.line_height(FONT_PX - 1.0)) * 0.5).round(),
                    FONT_PX - 1.0,
                    if i == active_idx {
                        theme.accent
                    } else {
                        theme.text
                    },
                );
                if i == active_idx {
                    let c = Vec2::new(r.right() - 14.0, r.center().y);
                    ctx.canvas.stroke_polyline(
                        &[
                            c + Vec2::new(-3.0, 0.0),
                            c + Vec2::new(-1.0, 2.5),
                            c + Vec2::new(3.5, -2.5),
                        ],
                        1.4,
                        theme.accent,
                        false,
                    );
                }
                self.push_hit(r, hit);
            }
        }

        // Provider Health popover (moved out of bottom-pinned sidebar block)
        if self.systems_popover_open && frame.fleet.width > 0.0 {
            let pop_w = 276.0_f32.min(bounds.width - 24.0);
            let row_h = 30.0;
            let pop_h = 12.0 + self.snap.providers.len() as f32 * row_h + 62.0;
            let pop = Rect::new(frame.fleet.x + 12.0, frame.fleet.y + 38.0, pop_w, pop_h);
            ctx.canvas
                .shadow(pop, 8.0, 16.0, subtle_shadow(&theme, 0.45));
            ctx.canvas.rounded_rect(pop, 8.0, theme.elevated);
            ctx.canvas.stroke_rect(pop, 8.0, 1.0, theme.border);
            let mut py = pop.y + 6.0;
            for (i, p) in self.snap.providers.iter().enumerate() {
                let row = Rect::new(pop.x + 4.0, py, pop.width - 8.0, row_h - 2.0);
                let hit = Hit::ProviderRow(i);
                if self.hover == Some(hit) {
                    ctx.canvas.rounded_rect(row, 5.0, theme.hover);
                }
                let (bg, fg) = badge_colors(p.kind, &theme);
                let badge = Rect::new(row.x + 8.0, row.y + 6.0, 24.0, 16.0);
                ctx.canvas.rounded_rect(badge, 3.0, bg);
                let cw = ctx.font.measure(p.kind.code(), 10.0).x;
                text_at(
                    ctx,
                    p.kind.code(),
                    (badge.x + (badge.width - cw) * 0.5).round(),
                    (badge.y + (badge.height - ctx.font.line_height(10.0)) * 0.5).round(),
                    10.0,
                    fg,
                );
                text_at(
                    ctx,
                    &fit(ctx.font, &p.title, SMALL_PX + 1.0, row.width - 120.0),
                    row.x + 38.0,
                    (row.y + (row.height - ctx.font.line_height(SMALL_PX + 1.0)) * 0.5).round(),
                    SMALL_PX + 1.0,
                    theme.text,
                );
                let scol = if p.ready {
                    theme.success
                } else {
                    theme.warning()
                };
                let sw = ctx.font.measure(&p.status, SMALL_PX).x;
                text_at(
                    ctx,
                    &p.status,
                    row.right() - sw - 8.0,
                    (row.y + (row.height - ctx.font.line_height(SMALL_PX)) * 0.5).round(),
                    SMALL_PX,
                    scol,
                );
                self.push_hit(row, hit);
                py += row_h;
            }
            ctx.canvas.fill_rect(
                Rect::new(pop.x + 8.0, py + 2.0, pop.width - 16.0, 1.0),
                theme.border,
            );
            py += 6.0;
            let harness = if self.snap.harness_calls == 0 {
                "Harness & MCP…"
            } else {
                "Harness calls & MCP…"
            };
            for (hit, label) in [
                (Hit::Harness, harness),
                (Hit::AgentData, "Open Agent Data…"),
            ] {
                let row = Rect::new(pop.x + 4.0, py, pop.width - 8.0, 24.0);
                if self.hover == Some(hit) {
                    ctx.canvas.rounded_rect(row, 5.0, theme.hover);
                }
                text_at(
                    ctx,
                    label,
                    row.x + 10.0,
                    (row.y + (row.height - ctx.font.line_height(SMALL_PX + 1.0)) * 0.5).round(),
                    SMALL_PX + 1.0,
                    theme.text,
                );
                self.push_hit(row, hit);
                py += 26.0;
            }
        }

        if self.history_open {
            self.paint_recent_chats(ctx, frame.history);
        }

        // Floating Diagnostics modal card (replaces dumping raw paths into chat transcript)
        if let Some((title, lines)) = &self.snap.diagnostics {
            ctx.canvas.fill_rect(
                bounds,
                Color::BLACK.with_alpha(if is_dark_theme(&theme) { 0.45 } else { 0.25 }),
            );
            let mw = 560.0_f32.min((bounds.width - 48.0).max(260.0));
            let mut wrapped = Vec::new();
            for line in lines {
                wrapped.extend(wrap(ctx.font, line, FONT_PX - 1.0, mw - 36.0));
            }
            let mh = (86.0 + wrapped.len().min(18) as f32 * 18.0).min(bounds.height - 48.0);
            let card = Rect::new(
                (bounds.x + (bounds.width - mw) * 0.5).round(),
                (bounds.y + (bounds.height - mh) * 0.5).round(),
                mw,
                mh,
            );
            ctx.canvas
                .shadow(card, 10.0, 24.0, subtle_shadow(&theme, 0.5));
            ctx.canvas.rounded_rect(card, 10.0, theme.elevated);
            ctx.canvas.stroke_rect(card, 10.0, 1.0, theme.border);
            text_semibold(
                ctx,
                title,
                card.x + 18.0,
                card.y + 14.0,
                TITLE_PX,
                theme.text,
            );
            let mut dy = card.y + 42.0;
            for line in wrapped.iter().take(18) {
                text_at(ctx, line, card.x + 18.0, dy, FONT_PX - 1.0, theme.muted);
                dy += 18.0;
            }
            let close_btn = Rect::new(card.right() - 88.0, card.bottom() - 38.0, 72.0, 26.0);
            ctx.canvas.rounded_rect(
                close_btn,
                6.0,
                if hovered(Hit::DismissDiagnostics) {
                    theme.accent.lerp(on_accent_fg(&theme), 0.14)
                } else {
                    theme.accent
                },
            );
            let lw = ctx.font.measure("Close", SMALL_PX + 1.0).x;
            text_at(
                ctx,
                "Close",
                (close_btn.x + (close_btn.width - lw) * 0.5).round(),
                (close_btn.y + (close_btn.height - ctx.font.line_height(SMALL_PX + 1.0)) * 0.5)
                    .round(),
                SMALL_PX + 1.0,
                on_accent_fg(&theme),
            );
            self.push_hit(close_btn, Hit::DismissDiagnostics);
        }
        // under a dialog or a popover of the view's own, the ribbon stays out of the way
        if self.rename.is_none()
            && self.snap.diagnostics.is_none()
            && !(self.picker_open || self.history_open || self.systems_popover_open)
            && self.open_menu.is_none()
        {
            self.paint_turns(ctx, frame.content);
        } else {
            self.paint_turns(ctx, Rect::ZERO);
        }
        self.paint_rename(ctx);
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) {
        let bounds = ctx.bounds;
        if self.rename.is_some() && self.rename_event(ctx, event) {
            return;
        }
        if self.handle_drag(ctx, event) {
            return;
        }
        if self.turns_event(ctx, event) {
            return;
        }
        match &event.event {
            InputEvent::MouseMotion(_) => self.update_pointer(ctx, event.mouse),
            InputEvent::Pointer(pointer) if pointer.phase == Phase::Move => {
                self.update_pointer(ctx, pointer.position);
            }
            InputEvent::Pointer(pointer)
                if pointer.phase == Phase::Cancel
                    || (pointer.phase == Phase::Up && pointer.button == MouseButton::Left) =>
            {
                if let Some(pressed) = self.pressed.take() {
                    ctx.release();
                    if pointer.phase == Phase::Up && self.hit_at(pointer.position) == Some(pressed)
                    {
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
                let list = self.fleet_list(bounds);
                let body = self.body_scroll_bounds.get();
                if !list.is_empty() && list.contains(event.mouse) {
                    let max = self.fleet_max_scroll(list);
                    let cur = self.fleet_scroll.get().min(max);
                    if scroll.unit == ScrollUnit::Lines {
                        let delta = scroll.delta.y * 3.0 * CHAT_ROW_H;
                        self.fleet_ease.wheel(cur, -delta, max);
                        ctx.request_smooth();
                    } else {
                        let delta = scroll.pixels(list.size()).y;
                        self.fleet_scroll.set((cur - delta).clamp(0.0, max));
                        self.fleet_ease.stop();
                        ctx.redraw();
                    }
                } else if body.contains(event.mouse) {
                    let row_height = match self.snap.stage {
                        Stage::Chat | Stage::Changes => LINE_H,
                        Stage::Inbox => INBOX_ROW_H,
                        Stage::Plan => LINE_H + 16.0,
                    };
                    let max = self.max_scroll.get();
                    let current = self.scroll.get().min(max);
                    if scroll.unit == ScrollUnit::Lines {
                        let delta = scroll.delta.y * 3.0 * row_height;
                        self.scroll_ease.wheel(current, -delta, max);
                        if self.snap.stage == Stage::Chat {
                            self.stick = (current - delta) >= max - 2.0;
                        }
                        ctx.request_smooth();
                    } else {
                        let delta = scroll.pixels(body.size()).y;
                        let next = (current - delta).clamp(0.0, max);
                        self.scroll.set(next);
                        self.scroll_ease.stop();
                        if self.snap.stage == Stage::Chat {
                            self.stick = next >= max - 2.0;
                        }
                        ctx.redraw();
                    }
                } else {
                    return;
                }
                ctx.consume();
            }
            InputEvent::Pointer(ptr)
                if ptr.phase == Phase::Down && ptr.button == MouseButton::Left =>
            {
                if !bounds.contains(ptr.position) {
                    return;
                }
                ctx.focus();
                ctx.consume();
                self.update_pointer(ctx, ptr.position);
                let hit = self.hit_at(ptr.position);
                if self.history_open && !matches!(hit, Some(Hit::History | Hit::RecentChat(_))) {
                    self.history_open = false;
                }
                if self.picker_open
                    && !matches!(hit, Some(Hit::ProviderOption(_) | Hit::ProviderPicker))
                {
                    self.picker_open = false;
                }
                if self.open_menu.is_some()
                    && !matches!(
                        hit,
                        Some(
                            Hit::MenuOption(_, _)
                                | Hit::ModelPill
                                | Hit::EffortPill
                                | Hit::ModePill
                        )
                    )
                {
                    self.open_menu = None;
                }
                if self.systems_popover_open
                    && !matches!(
                        hit,
                        Some(
                            Hit::SystemsHeader
                                | Hit::ProviderRow(_)
                                | Hit::Harness
                                | Hit::AgentData
                        )
                    )
                {
                    self.systems_popover_open = false;
                }
                if self.snap.diagnostics.is_some() && hit != Some(Hit::DismissDiagnostics) {
                    self.events.push(AgenticEvent::DismissDiagnostics);
                    ctx.redraw();
                    return;
                }
                match hit {
                    Some(Hit::FleetGrip) => {
                        let clicked_twice = self.fleet_click.take().is_some_and(|(time, point)| {
                            (0.0..=0.35).contains(&(event.time - time))
                                && point.distance_squared(ptr.position) <= 16.0
                        });
                        if clicked_twice {
                            self.fleet_width = DEFAULT_FLEET_W;
                        } else {
                            self.fleet_click = Some((event.time, ptr.position));
                            let edge = bounds.x + self.fleet_width(bounds);
                            self.drag = Some(Drag::Fleet {
                                grab: ptr.position.x - edge,
                            });
                            ctx.capture();
                        }
                    }
                    Some(Hit::ComposerGrip) => {
                        let height = self.frame(&ctx.font, bounds).composer.height;
                        self.drag = Some(Drag::ComposerHeight {
                            start: ptr.position.y,
                            height,
                        });
                        ctx.capture();
                    }
                    Some(Hit::Composer) => {
                        let frame = self.frame(&ctx.font, bounds);
                        let caret = self.composer_caret_at(&frame, &ctx.font, ptr.position);
                        let extend = event.modifiers.shift && self.focus == Some(Focus::Composer);
                        self.composer.set_caret(caret, extend);
                        self.focus_composer();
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
                ctx.redraw();
                ctx.request_smooth();
            }
            // When the fleet fits, keep the tab-like middle-click close shortcut.
            InputEvent::Pointer(ptr)
                if ptr.phase == Phase::Down && ptr.button == MouseButton::Middle =>
            {
                let list = self.fleet_list(bounds);
                if self.snap.diagnostics.is_none()
                    && !self.history_open
                    && !list.is_empty()
                    && list.contains(ptr.position)
                    && self.fleet_max_scroll(list) <= 0.0
                    && let Some(Hit::Chat(id) | Hit::CloseChat(id)) = self.hit_at(ptr.position)
                {
                    self.events.push(AgenticEvent::CloseChat(id));
                    ctx.consume();
                    ctx.redraw();
                }
            }
            InputEvent::Key {
                key, down: true, ..
            } if self.focus.is_some()
                || (*key == Key::Escape
                    && (self.snap.running
                        || self.history_open
                        || self.picker_open
                        || self.open_menu.is_some()
                        || self.systems_popover_open
                        || self.snap.diagnostics.is_some())) =>
            {
                let shift = event.modifiers.shift;
                let focus = self.focus;
                if focus == Some(Focus::Composer) && matches!(key, Key::Up | Key::Down) {
                    let frame = self.frame(&ctx.font, bounds);
                    let (_, _, row) = self.composer_visible_lines(&frame);
                    let next = if *key == Key::Up {
                        row.saturating_sub(1)
                    } else {
                        (row + 1).min(frame.composer_lines.len() - 1)
                    };
                    if next != row {
                        let line = &frame.composer_lines[row];
                        let x = ctx.font.offset_of(
                            &self.composer.text[line.clone()],
                            self.composer.caret.min(line.end) - line.start,
                            FONT_PX,
                        );
                        let next_line = &frame.composer_lines[next];
                        let caret = next_line.start
                            + ctx.font.index_at_x(
                                &self.composer.text[next_line.clone()],
                                x,
                                FONT_PX,
                            );
                        self.composer.set_caret(caret, shift);
                    }
                    ctx.redraw();
                    ctx.consume();
                    return;
                }
                if focus == Some(Focus::Composer) && event.modifiers.primary() {
                    let edit = match key {
                        Key::A => Some("composer-select"),
                        Key::C => Some("composer-copy"),
                        Key::X => Some("composer-cut"),
                        _ => None,
                    };
                    if let Some(edit) = edit {
                        self.edit_composer(edit, ctx);
                        ctx.consume();
                        return;
                    }
                }
                let field = if focus == Some(Focus::Filter) {
                    &mut self.filter
                } else {
                    &mut self.composer
                };
                let mut filter_changed = false;
                match *key {
                    Key::Enter | Key::KeypadEnter => {
                        if focus == Some(Focus::Composer) {
                            if shift {
                                field.insert("\n", true);
                            } else {
                                if !self.snap.running {
                                    let text = field.take();
                                    self.start_chat_with(text);
                                }
                            }
                        } else {
                            self.focus = Some(Focus::Composer);
                        }
                    }
                    Key::Escape => {
                        if self.snap.diagnostics.is_some() {
                            self.events.push(AgenticEvent::DismissDiagnostics);
                        } else if self.open_menu.is_some() {
                            self.open_menu = None;
                        } else if self.systems_popover_open {
                            self.systems_popover_open = false;
                        } else if self.picker_open {
                            self.picker_open = false;
                        } else if self.history_open {
                            self.history_open = false;
                        } else if focus == Some(Focus::Filter) && !field.text.is_empty() {
                            field.take();
                            filter_changed = true;
                        } else if self.snap.running {
                            self.events.push(AgenticEvent::Stop);
                        } else {
                            self.focus = None;
                        }
                    }
                    Key::Backspace => {
                        field.back();
                        filter_changed = focus == Some(Focus::Filter);
                    }
                    Key::Delete => {
                        field.delete();
                        filter_changed = focus == Some(Focus::Filter);
                    }
                    Key::Left => field.left(shift),
                    Key::Right => field.right(shift),
                    Key::Home => field.home(shift),
                    Key::End => field.end(shift),
                    _ => return,
                }
                if focus == Some(Focus::Composer)
                    && matches!(
                        key,
                        Key::Enter | Key::KeypadEnter | Key::Backspace | Key::Delete
                    )
                {
                    self.composer_manual_height = None;
                }
                if filter_changed {
                    let text = self.filter.text.clone();
                    self.events.push(AgenticEvent::Filter(text));
                }
                ctx.consume();
                ctx.redraw();
            }
            InputEvent::Text(text) | InputEvent::Paste(text) if self.focus.is_some() => {
                let focus = self.focus;
                if focus == Some(Focus::Filter) {
                    self.filter.insert(text, false);
                    let t = self.filter.text.clone();
                    self.events.push(AgenticEvent::Filter(t));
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
            InputEvent::Pointer(pointer)
                if pointer.phase == Phase::Up && pointer.button == MouseButton::Left =>
            {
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
        if self.pointer == Some(point) {
            ctx.redraw();
            ctx.consume();
            return true;
        }
        self.update_pointer(ctx, point);
        match drag {
            Drag::Fleet { grab } => {
                if self
                    .fleet_click
                    .is_some_and(|(_, origin)| origin.distance_squared(point) > 16.0)
                {
                    self.fleet_click = None;
                }
                self.fleet_width = (point.x - ctx.bounds.x - grab)
                    .clamp(MIN_FLEET_W, self.fleet_width_limit(ctx.bounds));
            }
            Drag::ComposerHeight { start, height } => {
                let height = (height + start - point.y).clamp(COMPOSER_MIN_H, COMPOSER_MAX_H);
                self.composer_max_height = height;
                self.composer_manual_height = Some(height);
            }
            Drag::ComposerSelection => {
                let frame = self.frame(&ctx.font, ctx.bounds);
                let caret = self.composer_caret_at(&frame, &ctx.font, point);
                self.composer.set_caret(caret, true);
            }
        }
        ctx.consume();
        ctx.redraw();
        ctx.request_smooth();
        true
    }

    fn push_hit(&self, rect: Rect, hit: Hit) {
        self.hits.borrow_mut().push((rect, hit));
    }

    fn paint_recent_chats(&self, ctx: &mut Paint<'_>, anchor: Rect) {
        let theme = *ctx.theme;
        let width = (ctx.bounds.width - 24.0).clamp(120.0, 270.0);
        let capacity = ((ctx.bounds.bottom() - anchor.bottom() - 44.0) / 28.0)
            .floor()
            .max(1.0) as usize;
        let count = self.snap.recent_chats.len().min(capacity);
        let menu = Rect::new(
            anchor.right() - width,
            anchor.bottom() + 6.0,
            width,
            38.0 + 28.0 * count.max(1) as f32,
        );
        ctx.canvas
            .shadow(menu, 8.0, 14.0, subtle_shadow(&theme, 0.4));
        ctx.canvas.rounded_rect(menu, 8.0, theme.elevated);
        ctx.canvas
            .stroke_rect(menu, 8.0, 1.0, theme.hairline_strong());
        text_semibold(
            ctx,
            "Recent chats",
            menu.x + 12.0,
            menu.y + 8.0,
            FONT_PX,
            theme.text,
        );
        if count == 0 {
            text_at(
                ctx,
                "No chats yet",
                menu.x + 12.0,
                menu.y + 37.0,
                FONT_PX,
                theme.muted,
            );
        }
        for (i, (id, title)) in self.snap.recent_chats.iter().take(count).enumerate() {
            let row = Rect::new(
                menu.x + 4.0,
                menu.y + 32.0 + i as f32 * 28.0,
                menu.width - 8.0,
                27.0,
            );
            let hit = Hit::RecentChat(*id);
            if self.snap.selected_chat == Some(*id) {
                ctx.canvas
                    .rounded_rect(row, 5.0, theme.accent.with_alpha(0.18));
            }
            ctx.canvas
                .rounded_rect(row, 5.0, theme.hover.with_alpha(self.interaction(hit)));
            text_at(
                ctx,
                &fit(ctx.font, title, FONT_PX, row.width - 18.0),
                row.x + 8.0,
                row.y + 5.0,
                FONT_PX,
                theme.text,
            );
            self.push_hit(row, hit);
        }
    }

    fn paint_composer_text(&self, ctx: &mut Paint<'_>, frame: &Frame, focused: bool) {
        let input = frame.composer_input;
        let theme = ctx.theme;
        let (first, end, caret_row) = self.composer_visible_lines(frame);
        ctx.canvas.clipped(input, |canvas| {
            if self.composer.text.is_empty() {
                canvas.text(
                    ctx.font,
                    "Write a message…",
                    input.min(),
                    FONT_PX,
                    theme.muted,
                );
            }
            let selection = self.composer.selection();
            for row in first..end {
                let line = &frame.composer_lines[row];
                let text = &self.composer.text[line.clone()];
                let y = input.y + (row - first) as f32 * LINE_H;
                let start = selection.start.max(line.start).min(line.end) - line.start;
                let end = selection.end.max(line.start).min(line.end) - line.start;
                if focused && start < end {
                    let left = ctx.font.offset_of(text, start, FONT_PX);
                    let right = ctx.font.offset_of(text, end, FONT_PX);
                    canvas.fill_rect(
                        Rect::new(input.x + left.min(right), y, (right - left).abs(), LINE_H),
                        theme.accent.with_alpha(0.3),
                    );
                }
                canvas.text(ctx.font, text, Vec2::new(input.x, y), FONT_PX, theme.text);
                if focused && row == caret_row {
                    let byte = self.composer.caret.min(line.end) - line.start;
                    let x = input.x + ctx.font.offset_of(text, byte, FONT_PX);
                    canvas.fill_rect(Rect::new(x, y, 1.5, 16.0), theme.accent);
                }
            }
        });
    }

    fn body_scroll_offset(&self, content: Rect, total_height: f32) -> f32 {
        let max = (total_height - content.height).max(0.0);
        self.max_scroll.set(max);
        let scroll = self.scroll.get().min(max);
        self.scroll.set(scroll);
        scroll
    }

    /// The middle of the stage, under the status line: what the open tab shows.
    fn paint_content(&self, ctx: &mut Paint<'_>, content: Rect) {
        self.max_scroll.set(0.0);
        if content.height <= 0.0 {
            return;
        }
        match self.snap.stage {
            Stage::Chat => {
                if self.snap.messages.is_empty() {
                    self.paint_welcome(ctx, content);
                } else {
                    self.paint_transcript(ctx, content);
                }
            }
            Stage::Inbox => self.paint_inbox(ctx, content),
            Stage::Changes => self.paint_changes(ctx, content),
            Stage::Plan => self.paint_plan(ctx, content),
        }
    }

    fn paint_welcome(&self, ctx: &mut Paint<'_>, content: Rect) {
        let theme = *ctx.theme;
        let cx = content.x + content.width * 0.5;
        let icon_rect = Rect::new((cx - 16.0).round(), content.y + 8.0, 32.0, 32.0);
        if !self.draw_codicon_centered(
            ctx,
            "sparkle",
            icon_rect,
            28.0,
            theme.text_dim().with_alpha(0.7),
        ) {
            ring(
                ctx,
                icon_rect.center(),
                11.0,
                theme.text_dim().with_alpha(0.7),
            );
        }
        let title = "Ask the agent";
        let tw = ctx.font.semibold().measure(title, 22.0).x;
        text_semibold(
            ctx,
            title,
            (cx - tw * 0.5).round(),
            content.y + 46.0,
            22.0,
            theme.text,
        );
        let hint = "Describe what you want done. The agent reads and edits the workspace with you watching.";
        let mut hy = content.y + 78.0;
        for line in wrap(ctx.font, hint, FONT_PX, (content.width - 48.0).max(80.0)) {
            let w = ctx.font.measure(&line, FONT_PX).x;
            text_at(
                ctx,
                &line,
                (cx - w * 0.5).round(),
                hy,
                FONT_PX,
                theme.text_dim(),
            );
            hy += 18.0;
        }
        let card_top = hy + 16.0;
        let card_w = (content.width - 48.0).min(560.0).max(160.0);
        let card_x = (cx - card_w * 0.5).round();
        for (i, starter) in Starter::ALL.into_iter().enumerate() {
            let card = Rect::new(card_x, card_top + i as f32 * 46.0, card_w, 38.0);
            if card.bottom() > content.bottom() {
                break;
            }
            let hot = self.hover == Some(Hit::Starter(starter));
            ctx.canvas
                .rounded_rect(card, 8.0, if hot { theme.hover } else { theme.raised() });
            ctx.canvas.stroke_rect(card, 8.0, 1.0, theme.hairline());
            let starter_icon = match starter {
                Starter::MapWorkspace => "map",
                Starter::ExplainFile => "file-code",
                Starter::RunTests => "beaker",
            };
            if !self.draw_codicon_centered(
                ctx,
                starter_icon,
                Rect::new(card.x + 10.0, card.y, 18.0, card.height),
                15.0,
                theme.text_dim(),
            ) {
                ring(
                    ctx,
                    Vec2::new(card.x + 19.0, card.center().y),
                    6.0,
                    theme.text_dim(),
                );
            }
            text_at(
                ctx,
                starter.label(),
                card.x + 36.0,
                (card.y + (card.height - ctx.font.line_height(FONT_PX)) * 0.5).round(),
                FONT_PX,
                theme.text,
            );
            self.push_hit(card, Hit::Starter(starter));
        }
    }

    fn paint_transcript(&self, ctx: &mut Paint<'_>, content: Rect) {
        use TranscriptEntry as Entry;

        let theme = *ctx.theme;
        let ui_font = ctx.font.clone();
        let semi_font = ctx.font.semibold();
        let mono_font = Font::mono();
        // Centered 760 px max reading column inside the stage.
        let col_w = TRANSCRIPT_MAX_W.min((content.width - 2.0 * PAD).max(120.0));
        let col_x = (content.x + (content.width - col_w) * 0.5).round();
        let bubble_pad_x = 14.0;
        let bubble_pad_y = BUBBLE_PAD_Y;
        let bubble_max_w = (col_w * 0.78).max(140.0);
        let bubble_inner_w = (bubble_max_w - bubble_pad_x * 2.0).max(80.0);
        let text_w = (col_w - 8.0).max(80.0);

        fn paint_span_rows(
            c: &mut horizon_graphics::Canvas,
            ui_font: &Font,
            semi_font: &Font,
            mono_font: &Font,
            rows: &[Vec<SpanLayout>],
            x0: f32,
            mut y: f32,
            px: f32,
            lh: f32,
            color: Color,
            theme: &Theme,
        ) {
            let code_px = (px - 0.5).max(10.5);
            for row in rows {
                for run in row {
                    let SpanLayout::Run {
                        text,
                        x,
                        w,
                        bold,
                        italic,
                        code,
                    } = run;
                    if *code {
                        let pr = Rect::new(x0 + *x, y + 1.0, *w, (lh - 2.0).max(14.0));
                        c.rounded_rect(pr, 4.0, theme.sunken());
                        c.stroke_rect(pr, 4.0, 1.0, theme.hairline());
                        c.text(
                            mono_font,
                            text,
                            Vec2::new(
                                pr.x + 4.0,
                                (pr.y + (pr.height - mono_font.line_height(code_px)) * 0.5).round(),
                            ),
                            code_px,
                            theme.accent_text(),
                        );
                    } else if *bold {
                        c.text(semi_font, text, Vec2::new(x0 + *x, y), px, color);
                    } else if *italic {
                        c.text(
                            ui_font,
                            text,
                            Vec2::new(x0 + *x, y),
                            px,
                            color.with_alpha(0.90),
                        );
                    } else {
                        c.text(ui_font, text, Vec2::new(x0 + *x, y), px, color);
                    }
                }
                y += lh;
            }
        }

        fn syntax_color(kind: SyntaxKind, theme: &Theme) -> Color {
            match kind {
                SyntaxKind::Plain => theme.text,
                SyntaxKind::Keyword => theme.accent_text(),
                SyntaxKind::StringLit => theme.success,
                SyntaxKind::Comment => theme.text_faint(),
                SyntaxKind::Number => theme.warning(),
                SyntaxKind::Type => theme.accent,
            }
        }

        // A message is laid out once and again only when it, the width or a font changed.
        let key = |expanded: bool| LayoutKey {
            col_w: col_w.to_bits(),
            ui_font: ui_font.id(),
            mono_font: mono_font.id(),
            expanded,
        };
        let fonts = TranscriptFonts {
            ui: &ui_font,
            semi: &semi_font,
            mono: &mono_font,
        };
        let mut layouts = self.transcript.borrow_mut();
        layouts.truncate(self.snap.messages.len());
        for (msg_idx, m) in self.snap.messages.iter().enumerate() {
            let key = key(self.expanded_tools.contains(&msg_idx));
            if layouts.get(msg_idx).is_some_and(|l| l.is_of(m, key)) {
                continue;
            }
            let layout = MessageLayout {
                key,
                role: m.role,
                error: m.error,
                text: m.text.clone(),
                entry: lay_out_message(&fonts, msg_idx, m, key.expanded, bubble_inner_w, text_w),
                _fonts: [ui_font.clone(), mono_font.clone()],
            };
            if let Some(slot) = layouts.get_mut(msg_idx) {
                *slot = layout;
            } else {
                layouts.push(layout);
            }
        }
        let entries: &[MessageLayout] = &layouts;

        let gap = 14.0;
        let streaming_h = if self.snap.running { 30.0 } else { 0.0 };
        let total: f32 = entries
            .iter()
            .map(|e| match &e.entry {
                Entry::User { h, .. }
                | Entry::Error { h, .. }
                | Entry::Notice { h, .. }
                | Entry::Tool { h, .. }
                | Entry::Agent { h, .. } => *h + gap,
            })
            .sum::<f32>()
            + streaming_h;
        let max = (total - content.height).max(0.0);
        self.max_scroll.set(max);
        let scroll = self.scroll.get().min(max);
        self.scroll.set(scroll);
        let mut y = content.y - scroll;
        let mut pending_hits: Vec<(Rect, Hit)> = Vec::new();
        let mut regions = self.message_regions.borrow_mut();
        let selected_chat = self.snap.selected_chat;
        let has_changes = !self.snap.changes.is_empty();
        let icon_font = self.icon_font.clone();
        let running = self.snap.running;
        let anim_t = self.anim_time;

        ctx.canvas.clipped(content, |c| {
            for (index, entry) in entries.iter().map(|e| &e.entry).enumerate() {
                let h = match entry {
                    Entry::User { h, .. }
                    | Entry::Error { h, .. }
                    | Entry::Notice { h, .. }
                    | Entry::Tool { h, .. }
                    | Entry::Agent { h, .. } => *h,
                };
                let visible = y + h >= content.y && y <= content.bottom();
                if visible {
                    if !matches!(entry, Entry::User { .. })
                        && let Some(chat) = selected_chat
                        && let Some(rect) = Rect::new(col_x, y, col_w, h).intersection(content)
                    {
                        regions.push((rect, MenuTarget::Message { chat, index }));
                    }
                    match entry {
                        Entry::Error { lines, h } => {
                            let card = Rect::new(col_x, y, col_w, *h);
                            c.rounded_rect(card, 10.0, theme.danger.with_alpha(0.10));
                            c.stroke_rect(card, 10.0, 1.0, theme.danger.with_alpha(0.45));
                            for (i, line) in lines.iter().enumerate() {
                                c.text(
                                    &ui_font,
                                    line,
                                    Vec2::new(card.x + 14.0, card.y + 12.0 + i as f32 * LINE_H),
                                    FONT_PX,
                                    theme.danger,
                                );
                            }
                            let btn = Rect::new(card.x + 14.0, card.bottom() - 34.0, 72.0, 24.0);
                            if btn.y >= content.y && btn.bottom() <= content.bottom() {
                                c.rounded_rect(
                                    btn,
                                    6.0,
                                    if self.hover == Some(Hit::Retry) {
                                        theme.danger.with_alpha(0.28)
                                    } else {
                                        theme.danger.with_alpha(0.18)
                                    },
                                );
                                c.stroke_rect(btn, 6.0, 1.0, theme.danger.with_alpha(0.55));
                                let lw = ui_font.measure("Retry", SMALL_PX + 1.0).x;
                                c.text(
                                    &ui_font,
                                    "Retry",
                                    Vec2::new(
                                        (btn.x + (btn.width - lw) * 0.5).round(),
                                        (btn.y
                                            + (btn.height - ui_font.line_height(SMALL_PX + 1.0))
                                                * 0.5)
                                            .round(),
                                    ),
                                    SMALL_PX + 1.0,
                                    theme.text,
                                );
                                pending_hits.push((btn, Hit::Retry));
                            }
                        }
                        Entry::User { lines, max_w, h } => {
                            let bw = (*max_w + bubble_pad_x * 2.0).clamp(60.0, bubble_max_w);
                            let bubble = Rect::new((col_x + col_w - bw).round(), y, bw, *h);
                            if let Some(chat) = selected_chat
                                && let Some(rect) = bubble.intersection(content)
                            {
                                regions.push((rect, MenuTarget::Message { chat, index }));
                            }
                            let outer = Rect::new(
                                bubble.x - 1.0,
                                bubble.y - 1.0,
                                bubble.width + 2.0,
                                bubble.height + 2.0,
                            );
                            c.rounded_rect_corners(
                                outer,
                                [13.0, 13.0, 5.0, 13.0],
                                theme.hairline(),
                            );
                            c.rounded_rect_corners(bubble, [12.0, 12.0, 4.0, 12.0], theme.raised());
                            for (i, line) in lines.iter().enumerate() {
                                c.text(
                                    &ui_font,
                                    line,
                                    Vec2::new(
                                        bubble.x + bubble_pad_x,
                                        bubble.y + bubble_pad_y + i as f32 * LINE_H,
                                    ),
                                    FONT_PX,
                                    theme.text,
                                );
                            }
                        }
                        Entry::Notice { lines, .. } => {
                            for (i, line) in lines.iter().enumerate() {
                                c.text(
                                    &ui_font,
                                    line,
                                    Vec2::new(col_x + 4.0, y + 3.0 + i as f32 * 16.0),
                                    SMALL_PX + 1.0,
                                    theme.text_dim(),
                                );
                            }
                        }
                        Entry::Tool {
                            msg_idx,
                            title,
                            summary,
                            output,
                            expanded,
                            failed,
                            h,
                        } => {
                            let card = Rect::new(col_x, y, col_w, *h);
                            let hdr = Rect::new(card.x, card.y, card.width, 32.0);
                            c.rounded_rect(card, 8.0, theme.sunken());
                            c.stroke_rect(card, 8.0, 1.0, theme.hairline());
                            let glow = self.interaction(Hit::ToggleTool(*msg_idx));
                            c.rounded_rect(hdr, 8.0, theme.hover.with_alpha(glow));
                            let (status_glyph, status_col) = if *failed {
                                ("error", theme.danger)
                            } else {
                                ("check", theme.success)
                            };
                            let icon_r = Rect::new(hdr.x + 10.0, hdr.y, 16.0, hdr.height);
                            if let (Some(font), Some(ch)) = (
                                icon_font.as_ref(),
                                crate::theme::Theme::codicon(status_glyph),
                            ) {
                                let mut buf = [0u8; 4];
                                let s = ch.encode_utf8(&mut buf);
                                let mw = font.measure(s, 13.0).x;
                                c.text(
                                    font,
                                    s,
                                    Vec2::new(
                                        (icon_r.x + (icon_r.width - mw) * 0.5).round(),
                                        (icon_r.y + (icon_r.height - font.line_height(13.0)) * 0.5)
                                            .round(),
                                    ),
                                    13.0,
                                    status_col,
                                );
                            } else {
                                c.circle(icon_r.center(), 3.5, status_col);
                            }
                            let tx = hdr.x + 32.0;
                            let ty =
                                (hdr.y + (hdr.height - semi_font.line_height(12.5)) * 0.5).round();
                            let title_shown = fit(&semi_font, title, 12.5, 220.0);
                            c.text(
                                &semi_font,
                                &title_shown,
                                Vec2::new(tx, ty),
                                12.5,
                                theme.text,
                            );
                            let tw = semi_font.measure(&title_shown, 12.5).x;
                            if !summary.is_empty() {
                                let avail = (hdr.right() - (tx + tw + 40.0)).max(0.0);
                                if avail > 24.0 {
                                    let sum = fit(&ui_font, summary, 11.5, avail);
                                    c.text(
                                        &ui_font,
                                        &sum,
                                        Vec2::new(
                                            tx + tw + 8.0,
                                            (hdr.y
                                                + (hdr.height - ui_font.line_height(11.5)) * 0.5)
                                                .round(),
                                        ),
                                        11.5,
                                        theme.text_dim(),
                                    );
                                }
                            }
                            let chev_name = if *expanded {
                                "chevron-down"
                            } else {
                                "chevron-right"
                            };
                            if !output.is_empty() {
                                if let (Some(font), Some(ch)) =
                                    (icon_font.as_ref(), crate::theme::Theme::codicon(chev_name))
                                {
                                    let mut buf = [0u8; 4];
                                    let s = ch.encode_utf8(&mut buf);
                                    c.text(
                                        font,
                                        s,
                                        Vec2::new(
                                            hdr.right() - 22.0,
                                            (hdr.y + (hdr.height - font.line_height(13.0)) * 0.5)
                                                .round(),
                                        ),
                                        13.0,
                                        theme.text_dim(),
                                    );
                                }
                                if hdr.y >= content.y && hdr.bottom() <= content.bottom() {
                                    pending_hits.push((hdr, Hit::ToggleTool(*msg_idx)));
                                }
                            }
                            if *expanded && !output.is_empty() {
                                c.fill_rect(
                                    Rect::new(card.x + 1.0, hdr.bottom(), card.width - 2.0, 1.0),
                                    theme.hairline(),
                                );
                                let out_area = Rect::new(
                                    card.x + 10.0,
                                    hdr.bottom() + 6.0,
                                    card.width - 20.0,
                                    (card.bottom() - hdr.bottom() - 10.0).max(0.0),
                                );
                                c.clipped(out_area, |c| {
                                    for (li, line) in output.lines().take(18).enumerate() {
                                        c.text(
                                            &mono_font,
                                            &fit(&mono_font, line, 11.5, out_area.width),
                                            Vec2::new(out_area.x, out_area.y + li as f32 * 16.0),
                                            11.5,
                                            theme.text_dim(),
                                        );
                                    }
                                });
                            }
                        }
                        Entry::Agent {
                            msg_idx, blocks, ..
                        } => {
                            let mut by = y;
                            for (block, blk) in blocks.iter().enumerate() {
                                match blk {
                                    RenderedMd::Heading { px, lh, rows } => {
                                        by += 4.0;
                                        paint_span_rows(
                                            c,
                                            &semi_font,
                                            &semi_font,
                                            &mono_font,
                                            rows,
                                            col_x + 4.0,
                                            by,
                                            *px,
                                            *lh,
                                            theme.text,
                                            &theme,
                                        );
                                        by += rows.len() as f32 * *lh + 6.0;
                                    }
                                    RenderedMd::Para { rows } => {
                                        paint_span_rows(
                                            c,
                                            &ui_font,
                                            &semi_font,
                                            &mono_font,
                                            rows,
                                            col_x + 4.0,
                                            by,
                                            13.5,
                                            20.0,
                                            theme.text,
                                            &theme,
                                        );
                                        by += rows.len() as f32 * 20.0 + 6.0;
                                    }
                                    RenderedMd::List {
                                        indent,
                                        marker,
                                        rows,
                                    } => {
                                        c.text(
                                            &semi_font,
                                            marker,
                                            Vec2::new(col_x + *indent - 12.0, by),
                                            13.5,
                                            theme.accent_text(),
                                        );
                                        paint_span_rows(
                                            c,
                                            &ui_font,
                                            &semi_font,
                                            &mono_font,
                                            rows,
                                            col_x + *indent,
                                            by,
                                            13.5,
                                            20.0,
                                            theme.text,
                                            &theme,
                                        );
                                        by += rows.len() as f32 * 20.0 + 4.0;
                                    }
                                    RenderedMd::Quote { rows } => {
                                        let qh = rows.len() as f32 * 20.0 + 4.0;
                                        c.fill_rect(
                                            Rect::new(col_x + 4.0, by + 1.0, 3.0, qh),
                                            theme.accent,
                                        );
                                        paint_span_rows(
                                            c,
                                            &ui_font,
                                            &semi_font,
                                            &mono_font,
                                            rows,
                                            col_x + 16.0,
                                            by + 2.0,
                                            13.5,
                                            20.0,
                                            theme.text_dim(),
                                            &theme,
                                        );
                                        by += qh + 6.0;
                                    }
                                    RenderedMd::Code { lang, lines, .. } => {
                                        let ch = 28.0 + 12.0 + lines.len() as f32 * 17.0;
                                        let well =
                                            Rect::new(col_x + 2.0, by, (col_w - 4.0).max(80.0), ch);
                                        if let Some(chat) = selected_chat
                                            && let Some(rect) = well.intersection(content)
                                        {
                                            regions.push((
                                                rect,
                                                MenuTarget::Code {
                                                    chat,
                                                    index: *msg_idx,
                                                    block,
                                                },
                                            ));
                                        }
                                        let hdr = Rect::new(well.x, well.y, well.width, 28.0);
                                        c.rounded_rect(well, 8.0, theme.sunken());
                                        c.rounded_rect_corners(
                                            hdr,
                                            [8.0, 8.0, 0.0, 0.0],
                                            theme.raised(),
                                        );
                                        c.fill_rect(
                                            Rect::new(hdr.x, hdr.bottom() - 1.0, hdr.width, 1.0),
                                            theme.hairline(),
                                        );
                                        c.stroke_rect(well, 8.0, 1.0, theme.hairline());
                                        let lang_label = if lang.is_empty() {
                                            "code"
                                        } else {
                                            lang.as_str()
                                        };
                                        c.text(
                                            &ui_font,
                                            lang_label,
                                            Vec2::new(
                                                hdr.x + 12.0,
                                                (hdr.y
                                                    + (hdr.height - ui_font.line_height(11.5))
                                                        * 0.5)
                                                    .round(),
                                            ),
                                            11.5,
                                            theme.text_dim(),
                                        );
                                        let copy = Hit::CopyCode(*msg_idx, block);
                                        let cp_btn =
                                            Rect::new(hdr.right() - 62.0, hdr.y + 4.0, 54.0, 20.0);
                                        c.rounded_rect(
                                            cp_btn,
                                            4.0,
                                            theme.hover.with_alpha(self.interaction(copy)),
                                        );
                                        c.text(
                                            &ui_font,
                                            "Copy",
                                            Vec2::new(
                                                cp_btn.x + 14.0,
                                                (cp_btn.y
                                                    + (cp_btn.height - ui_font.line_height(11.0))
                                                        * 0.5)
                                                    .round(),
                                            ),
                                            11.0,
                                            theme.text_dim(),
                                        );
                                        if cp_btn.y >= content.y
                                            && cp_btn.bottom() <= content.bottom()
                                        {
                                            pending_hits.push((cp_btn, copy));
                                        }
                                        let code_area = Rect::new(
                                            well.x + 12.0,
                                            hdr.bottom() + 6.0,
                                            well.width - 24.0,
                                            (ch - 34.0).max(0.0),
                                        );
                                        c.clipped(code_area, |c| {
                                            for (li, line) in lines.iter().enumerate() {
                                                let mut lx = code_area.x;
                                                let ly = code_area.y + li as f32 * 17.0;
                                                for (kind, tok) in tokenize_code_line(line) {
                                                    c.text(
                                                        &mono_font,
                                                        tok,
                                                        Vec2::new(lx, ly),
                                                        12.0,
                                                        syntax_color(kind, &theme),
                                                    );
                                                    lx += mono_font.measure(tok, 12.0).x;
                                                    if lx > code_area.right() {
                                                        break;
                                                    }
                                                }
                                            }
                                        });
                                        by += ch + 8.0;
                                    }
                                    RenderedMd::Table {
                                        col_w: tcw,
                                        headers,
                                        rows,
                                    } => {
                                        let table_w =
                                            (*tcw * headers.len().max(1) as f32).min(text_w);
                                        let cell_w = table_w / headers.len().max(1) as f32;
                                        let hr = Rect::new(col_x + 2.0, by, table_w, 26.0);
                                        c.rounded_rect_corners(
                                            hr,
                                            [6.0, 6.0, 0.0, 0.0],
                                            theme.raised(),
                                        );
                                        for (ci, hcell) in headers.iter().enumerate() {
                                            c.text(
                                                &semi_font,
                                                &fit(&semi_font, hcell, 12.0, cell_w - 14.0),
                                                Vec2::new(
                                                    hr.x + ci as f32 * cell_w + 8.0,
                                                    hr.y + 5.0,
                                                ),
                                                12.0,
                                                theme.text,
                                            );
                                        }
                                        c.fill_rect(
                                            Rect::new(hr.x, hr.bottom() - 1.0, hr.width, 1.0),
                                            theme.hairline(),
                                        );
                                        let mut ry = hr.bottom();
                                        for trow in rows {
                                            for (ci, cell) in trow.iter().enumerate() {
                                                c.text(
                                                    &ui_font,
                                                    &fit(&ui_font, cell, 12.0, cell_w - 14.0),
                                                    Vec2::new(
                                                        hr.x + ci as f32 * cell_w + 8.0,
                                                        ry + 5.0,
                                                    ),
                                                    12.0,
                                                    theme.text,
                                                );
                                            }
                                            ry += 25.0;
                                            c.fill_rect(
                                                Rect::new(hr.x, ry - 1.0, hr.width, 1.0),
                                                theme.hairline(),
                                            );
                                        }
                                        by = ry + 8.0;
                                    }
                                    RenderedMd::Rule => {
                                        c.fill_rect(
                                            Rect::new(col_x + 4.0, by + 6.0, text_w, 1.0),
                                            theme.hairline(),
                                        );
                                        by += 14.0;
                                    }
                                }
                            }
                            // Ghost action row under assistant turn: Copy / Retry / Changes
                            let act_y = by + 2.0;
                            if act_y >= content.y && act_y + 22.0 <= content.bottom() {
                                let copy = Hit::CopyMessage(*msg_idx);
                                let copy_r = Rect::new(col_x + 2.0, act_y, 52.0, 22.0);
                                let retry_r = Rect::new(copy_r.right() + 6.0, act_y, 52.0, 22.0);
                                if self.hover == Some(copy) {
                                    c.rounded_rect(copy_r, 5.0, theme.hover);
                                }
                                c.text(
                                    &ui_font,
                                    "Copy",
                                    Vec2::new(copy_r.x + 10.0, act_y + 4.0),
                                    11.5,
                                    theme.text_dim(),
                                );
                                pending_hits.push((copy_r, copy));

                                if self.hover == Some(Hit::Retry) {
                                    c.rounded_rect(retry_r, 5.0, theme.hover);
                                }
                                c.text(
                                    &ui_font,
                                    "Retry",
                                    Vec2::new(retry_r.x + 10.0, act_y + 4.0),
                                    11.5,
                                    theme.text_dim(),
                                );
                                pending_hits.push((retry_r, Hit::Retry));

                                if has_changes {
                                    let ch_r = Rect::new(retry_r.right() + 6.0, act_y, 68.0, 22.0);
                                    if self.hover == Some(Hit::OpenChangesStage) {
                                        c.rounded_rect(ch_r, 5.0, theme.hover);
                                    }
                                    c.text(
                                        &ui_font,
                                        "Changes",
                                        Vec2::new(ch_r.x + 10.0, act_y + 4.0),
                                        11.5,
                                        theme.text_dim(),
                                    );
                                    pending_hits.push((ch_r, Hit::OpenChangesStage));
                                }
                            }
                        }
                    }
                }
                y += h + gap;
            }
            // Smooth 3-dot pulsing streaming indicator at tail of active turn.
            if running && y <= content.bottom() {
                for di in 0..3 {
                    let phase = (anim_t * 4.5 - di as f32 * 0.7).sin() * 0.5 + 0.5;
                    let radius = 2.8 + phase * 1.1;
                    c.circle(
                        Vec2::new(col_x + 10.0 + di as f32 * 12.0, y + 10.0),
                        radius,
                        theme.accent.with_alpha(0.35 + phase * 0.65),
                    );
                }
            }
        });
        for (r, h) in pending_hits {
            self.push_hit(r, h);
        }
        if max > 0.0 {
            let track = content.height;
            let thumb_h = (content.height / total * track).max(24.0);
            let thumb_y = content.y + (scroll / max) * (track - thumb_h);
            ctx.canvas.rounded_rect(
                Rect::new(content.x + content.width - 5.0, thumb_y, 3.0, thumb_h),
                1.5,
                theme.border,
            );
        }
    }

    fn paint_empty(&self, ctx: &mut Paint<'_>, content: Rect, title: &str, hint: &str) {
        let theme = *ctx.theme;
        let cx = content.x + content.width * 0.5;
        let cy = content.y + (content.height * 0.36).max(60.0);
        let icon_name = match self.snap.stage {
            Stage::Inbox => "inbox",
            Stage::Changes => "diff",
            Stage::Plan => "checklist",
            Stage::Chat => "sparkle",
        };
        if !self.draw_codicon_centered(
            ctx,
            icon_name,
            Rect::new((cx - 16.0).round(), (cy - 44.0).round(), 32.0, 32.0),
            28.0,
            theme.text_dim().with_alpha(0.65),
        ) {
            ring(
                ctx,
                Vec2::new(cx, cy - 28.0),
                11.0,
                theme.text_dim().with_alpha(0.65),
            );
        }
        let tw = ctx.font.semibold().measure(title, 15.0).x;
        text_semibold(
            ctx,
            title,
            (cx - tw * 0.5).round(),
            cy.round(),
            15.0,
            theme.text,
        );
        let mut hy = cy + 26.0;
        for line in wrap(ctx.font, hint, FONT_PX, (content.width - 60.0).max(80.0)) {
            let w = ctx.font.measure(&line, FONT_PX).x;
            text_at(
                ctx,
                &line,
                (cx - w * 0.5).round(),
                hy.round(),
                FONT_PX,
                theme.text_dim(),
            );
            hy += 18.0;
        }
    }

    fn paint_inbox(&self, ctx: &mut Paint<'_>, content: Rect) {
        let theme = *ctx.theme;
        if self.snap.inbox.is_empty() {
            self.paint_empty(ctx, content, "Nothing needs you", "An agent that stops to ask something, or finishes while you were away, shows up here.");
            return;
        }
        let total = self.snap.inbox.len() as f32 * INBOX_ROW_H;
        let scroll = self.body_scroll_offset(content, total);
        let row_rect = |i| {
            Rect::new(
                content.x,
                content.y + i as f32 * INBOX_ROW_H - scroll,
                content.width,
                44.0,
            )
        };
        ctx.canvas.clipped(content, |c| {
            for (i, item) in self.snap.inbox.iter().enumerate() {
                let row = row_rect(i);
                if row.bottom() <= content.y {
                    continue;
                }
                if row.y > content.y + content.height {
                    break;
                }
                let hot = self.hover == Some(Hit::InboxRow(item.chat));
                c.rounded_rect(row, 7.0, if hot { theme.hover } else { theme.elevated });
                c.circle(Vec2::new(row.x + 16.0, row.y + 22.0), 4.0, theme.warning());
                c.text(
                    ctx.font,
                    &fit(ctx.font, &item.title, FONT_PX, row.width - 50.0),
                    Vec2::new(row.x + 30.0, row.y + 6.0),
                    FONT_PX,
                    theme.text,
                );
                c.text(
                    ctx.font,
                    &fit(ctx.font, &item.why, SMALL_PX, row.width - 50.0),
                    Vec2::new(row.x + 30.0, row.y + 25.0),
                    SMALL_PX,
                    theme.muted,
                );
            }
        });
        for (i, item) in self.snap.inbox.iter().enumerate() {
            if let Some(row) = row_rect(i).intersection(content) {
                self.push_hit(row, Hit::InboxRow(item.chat));
            }
        }
    }

    fn paint_changes(&self, ctx: &mut Paint<'_>, content: Rect) {
        let theme = *ctx.theme;
        if self.snap.changes.is_empty() {
            self.merged_paths.borrow_mut().clear();
            self.paint_empty(
                ctx,
                content,
                "No changes yet",
                "Files the agent edits are listed here with what was removed and what was added.",
            );
            return;
        }
        // Merge multiple MultiEdit / Edit hunks targeting the same file into one card.
        struct DiffLine {
            added: bool,
            lineno: usize,
            text: String,
            highlight: Option<std::ops::Range<usize>>,
        }
        struct MergedFile {
            path: String,
            added: usize,
            removed: usize,
            lines: Vec<DiffLine>,
        }
        let mut merged: Vec<MergedFile> = Vec::new();
        for change in &self.snap.changes {
            let entry = match merged.iter_mut().find(|m| m.path == change.path) {
                Some(existing) => existing,
                None => {
                    merged.push(MergedFile {
                        path: change.path.clone(),
                        added: 0,
                        removed: 0,
                        lines: Vec::new(),
                    });
                    merged.last_mut().expect("just pushed")
                }
            };
            let old_lines: Vec<&str> = change.old.lines().collect();
            let new_lines: Vec<&str> = change.new.lines().collect();
            let pair_count = old_lines.len().min(new_lines.len());
            for (idx, l) in old_lines.iter().enumerate() {
                let hl = if idx < pair_count {
                    diff_changed_spans(l, new_lines[idx]).0
                } else {
                    None
                };
                entry.removed += 1;
                entry.lines.push(DiffLine {
                    added: false,
                    lineno: entry.removed,
                    text: (*l).to_owned(),
                    highlight: hl,
                });
            }
            for (idx, l) in new_lines.iter().enumerate() {
                let hl = if idx < pair_count {
                    diff_changed_spans(old_lines[idx], l).1
                } else {
                    None
                };
                entry.added += 1;
                entry.lines.push(DiffLine {
                    added: true,
                    lineno: entry.added,
                    text: (*l).to_owned(),
                    highlight: hl,
                });
            }
        }
        *self.merged_paths.borrow_mut() = merged.iter().map(|m| m.path.clone()).collect();

        let mono_font = Font::mono();
        let diff_row_h = 18.0_f32;
        let card_h_of = |m: &MergedFile| -> (usize, bool, f32) {
            let expanded = self.expanded_changes.contains(&m.path);
            let shown = if expanded {
                m.lines.len()
            } else {
                m.lines.len().min(CHANGES_COLLAPSE_LINES)
            };
            let has_toggle = m.lines.len() > CHANGES_COLLAPSE_LINES;
            let h = 40.0 + shown as f32 * diff_row_h + if has_toggle { 26.0 } else { 8.0 };
            (shown, has_toggle, h)
        };
        let total: f32 = merged.iter().map(|m| card_h_of(m).2 + 12.0).sum();
        let max = (total - content.height).max(0.0);
        self.max_scroll.set(max);
        let scroll = self.scroll.get().min(max);
        self.scroll.set(scroll);
        let mut y = content.y - scroll;
        let mut pending_hits: Vec<(Rect, Hit)> = Vec::new();

        ctx.canvas.clipped(content, |c| {
            for (i, file) in merged.iter().enumerate() {
                let (shown, has_toggle, h) = card_h_of(file);
                let card = Rect::new(content.x, y, content.width, h);
                if card.bottom() >= content.y && card.y <= content.bottom() {
                    let hot = self.hover == Some(Hit::OpenChange(i));
                    c.rounded_rect(card, 8.0, if hot { theme.hover } else { theme.elevated });
                    c.stroke_rect(card, 8.0, 1.0, theme.hairline());
                    let reject_r = Rect::new(card.right() - 68.0, y + 7.0, 58.0, 22.0);
                    let accept_r = Rect::new(reject_r.x - 64.0, y + 7.0, 58.0, 22.0);
                    let counts = format!("+{} -{}", file.added, file.removed);
                    let cw = ctx.font.measure(&counts, SMALL_PX).x;
                    c.text(
                        &ctx.font.semibold(),
                        &fit(
                            &ctx.font.semibold(),
                            &file.path,
                            FONT_PX - 1.0,
                            (accept_r.x - card.x - cw - 30.0).max(40.0),
                        ),
                        Vec2::new(card.x + 12.0, y + 10.0),
                        FONT_PX - 1.0,
                        theme.text,
                    );
                    c.text(
                        ctx.font,
                        &counts,
                        Vec2::new(accept_r.x - cw - 12.0, y + 11.0),
                        SMALL_PX,
                        theme.success,
                    );
                    // Accept / Reject buttons
                    c.rounded_rect(
                        accept_r,
                        5.0,
                        if self.hover == Some(Hit::AcceptChange(i)) {
                            theme.success.with_alpha(0.30)
                        } else {
                            theme.success.with_alpha(0.18)
                        },
                    );
                    let aw = ctx.font.measure("Accept", SMALL_PX).x;
                    c.text(
                        ctx.font,
                        "Accept",
                        Vec2::new(
                            (accept_r.x + (accept_r.width - aw) * 0.5).round(),
                            (accept_r.y + (accept_r.height - ctx.font.line_height(SMALL_PX)) * 0.5)
                                .round(),
                        ),
                        SMALL_PX,
                        theme.success,
                    );
                    c.rounded_rect(
                        reject_r,
                        5.0,
                        if self.hover == Some(Hit::RejectChange(i)) {
                            theme.danger.with_alpha(0.30)
                        } else {
                            theme.danger.with_alpha(0.18)
                        },
                    );
                    let rw = ctx.font.measure("Reject", SMALL_PX).x;
                    c.text(
                        ctx.font,
                        "Reject",
                        Vec2::new(
                            (reject_r.x + (reject_r.width - rw) * 0.5).round(),
                            (reject_r.y + (reject_r.height - ctx.font.line_height(SMALL_PX)) * 0.5)
                                .round(),
                        ),
                        SMALL_PX,
                        theme.danger,
                    );

                    let gutter_w = 34.0;
                    let code_x = card.x + 8.0 + gutter_w + 18.0;
                    let code_max_w = (card.right() - code_x - 12.0).max(20.0);
                    c.fill_rect(
                        Rect::new(card.x + 1.0, y + 35.0, card.width - 2.0, 1.0),
                        theme.hairline(),
                    );
                    for (k, dline) in file.lines.iter().take(shown).enumerate() {
                        let ly = y + 36.0 + k as f32 * diff_row_h;
                        let tint = if dline.added {
                            theme.success
                        } else {
                            theme.danger
                        };
                        c.fill_rect(
                            Rect::new(card.x + 1.0, ly, card.width - 2.0, diff_row_h),
                            tint.with_alpha(0.14),
                        );
                        // Right-aligned line number gutter in text_faint()
                        let num = dline.lineno.to_string();
                        let nw = mono_font.measure(&num, 11.0).x;
                        let text_y =
                            (ly + (diff_row_h - mono_font.line_height(11.5)) * 0.5).round();
                        c.text(
                            &mono_font,
                            &num,
                            Vec2::new(card.x + 8.0 + gutter_w - nw - 4.0, text_y),
                            11.0,
                            theme.text_faint(),
                        );
                        // +/- sign marker
                        let sign = if dline.added { "+" } else { "-" };
                        c.text(
                            &mono_font,
                            sign,
                            Vec2::new(card.x + 8.0 + gutter_w + 4.0, text_y),
                            11.5,
                            tint,
                        );
                        // Optional intra-line changed-span highlight
                        let line_area = Rect::new(code_x, ly, code_max_w, diff_row_h);
                        c.clipped(line_area, |c| {
                            if let Some(range) = &dline.highlight {
                                if dline.text.is_char_boundary(range.start)
                                    && dline.text.is_char_boundary(range.end)
                                {
                                    let before_w =
                                        mono_font.measure(&dline.text[..range.start], 11.5).x;
                                    let mid_w = mono_font
                                        .measure(&dline.text[range.clone()], 11.5)
                                        .x
                                        .max(3.0);
                                    c.fill_rect(
                                        Rect::new(
                                            code_x + before_w,
                                            ly + 1.0,
                                            mid_w,
                                            diff_row_h - 2.0,
                                        ),
                                        tint.with_alpha(0.28),
                                    );
                                }
                            }
                            c.text(
                                &mono_font,
                                &dline.text,
                                Vec2::new(code_x, text_y),
                                11.5,
                                theme.text,
                            );
                        });
                    }

                    if has_toggle {
                        let expanded = self.expanded_changes.contains(&file.path);
                        let label = if expanded {
                            "Show less".to_owned()
                        } else {
                            format!("Show all {} lines", file.lines.len())
                        };
                        let tr = Rect::new(card.x + 12.0, card.bottom() - 22.0, 140.0, 18.0);
                        c.text(
                            ctx.font,
                            &label,
                            Vec2::new(tr.x, tr.y + 2.0),
                            SMALL_PX,
                            theme.accent,
                        );
                        if tr.y >= content.y && tr.bottom() <= content.bottom() {
                            pending_hits.push((tr, Hit::ToggleChangeExpand(i)));
                        }
                    }

                    // Push hits only for the visible portion inside `content`.
                    if accept_r.y >= content.y && accept_r.bottom() <= content.bottom() {
                        pending_hits.push((accept_r, Hit::AcceptChange(i)));
                        pending_hits.push((reject_r, Hit::RejectChange(i)));
                    }
                    let hdr_hit = Rect::new(card.x, y.max(content.y), accept_r.x - card.x, 32.0);
                    if hdr_hit.height > 0.0 && hdr_hit.y < content.bottom() {
                        pending_hits.push((hdr_hit, Hit::OpenChange(i)));
                    }
                }
                y += h + 12.0;
            }
        });
        for (r, h) in pending_hits {
            self.push_hit(r, h);
        }
    }

    fn paint_plan(&self, ctx: &mut Paint<'_>, content: Rect) {
        let theme = *ctx.theme;
        if self.snap.plan.is_empty() {
            self.paint_empty(
                ctx,
                content,
                "No plan yet",
                "When an agent lays out its steps, they are listed here and ticked off as it goes.",
            );
            return;
        }
        let inner_w = content.width - 50.0;
        let lines: Vec<_> = self
            .snap
            .plan
            .iter()
            .map(|item| wrap(ctx.font, &item.text, FONT_PX, inner_w))
            .collect();
        let row_height = |line_count: usize| line_count as f32 * LINE_H + 16.0;
        let total = lines.iter().map(|lines| row_height(lines.len())).sum();
        let mut y = content.y - self.body_scroll_offset(content, total);
        ctx.canvas.clipped(content, |c| {
            for (item, lines) in self.snap.plan.iter().zip(lines) {
                let h = row_height(lines.len());
                if y + h <= content.y {
                    y += h;
                    continue;
                }
                if y >= content.bottom() {
                    break;
                }
                let center = Vec2::new(content.x + 18.0, y + 14.0);
                match item.state {
                    PlanState::Done => {
                        c.circle(center, 7.0, theme.success.with_alpha(0.8));
                        c.stroke_polyline(
                            &[
                                center + Vec2::new(-3.0, 0.0),
                                center + Vec2::new(-1.0, 2.5),
                                center + Vec2::new(3.5, -2.5),
                            ],
                            1.5,
                            theme.background,
                            false,
                        );
                    }
                    PlanState::Active => {
                        c.circle(center, 7.0, theme.accent);
                        c.circle(center, 2.5, theme.background);
                    }
                    PlanState::Pending => c.stroke_rect(
                        Rect::new(center.x - 7.0, center.y - 7.0, 14.0, 14.0),
                        7.0,
                        1.2,
                        theme.muted,
                    ),
                }
                let color = if item.state == PlanState::Pending {
                    theme.muted
                } else {
                    theme.text
                };
                for (i, line) in lines.iter().enumerate() {
                    c.text(
                        ctx.font,
                        line,
                        Vec2::new(content.x + 36.0, y + 5.0 + i as f32 * LINE_H),
                        FONT_PX,
                        color,
                    );
                }
                y += h;
            }
        });
    }
}
