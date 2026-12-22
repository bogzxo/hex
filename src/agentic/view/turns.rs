//! The turn-history ribbon and the agents' questions: a chip in the top right of the content, and
//! the list it opens with what can be taken back and what is being asked.
//!
//! The rows are built when something changes, so painting them allocates nothing.

use std::cell::{Cell, RefCell};
use std::fmt::Write as _;

use super::{
    AgenticEvent, AgenticView, Event, EventCtx, FONT_PX, InputEvent, Key, MouseButton, Paint,
    Phase, Rect, ScrollUnit, Vec2, fit, text_at,
};
use crate::agentic::undo::TurnSummary;

const ROW_H: f32 = 26.0;
const CHIP_H: f32 = 24.0;
const PANEL_W: f32 = 460.0;
const PAD: f32 = 10.0;
const INDENT: f32 = 14.0;
/// The most typed in a reply.
const MOST_REPLY: usize = 500;

/// A question waiting beside a line of code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuestionRow {
    pub id: u64,
    /// The file's name.
    pub name: String,
    /// 1-based.
    pub line: usize,
    pub question: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TurnHit {
    Chip,
    Expand(u32),
    UndoTurn(u32),
    UndoFile(u32, usize),
    UndoHunk(u32, usize, usize),
    Yes(u64),
    No(u64),
    Reply(u64),
    SendReply,
    Open(u64),
}

#[derive(Debug, Default)]
struct Row {
    indent: f32,
    text: String,
    muted: bool,
    /// What clicking the text does.
    main: Option<TurnHit>,
    /// Buttons, right to left.
    buttons: Vec<(&'static str, TurnHit)>,
}

#[derive(Debug, Default)]
pub(super) struct TurnsRibbon {
    turns: Vec<TurnSummary>,
    questions: Vec<QuestionRow>,
    open: bool,
    expanded: Option<u32>,
    /// The question being replied to, and what is typed so far.
    reply: Option<(u64, String)>,
    chip: String,
    rows: Vec<Row>,
    scroll: f32,
    max_scroll: Cell<f32>,
    hits: RefCell<Vec<(Rect, TurnHit)>>,
    chip_rect: Cell<Rect>,
    panel: Cell<Rect>,
    hover: Option<TurnHit>,
}

impl TurnsRibbon {
    fn hit_at(&self, point: Vec2) -> Option<TurnHit> {
        self.hits
            .borrow()
            .iter()
            .rev()
            .find(|(rect, _)| rect.contains(point))
            .map(|(_, hit)| *hit)
    }

    /// Whether `point` is on the chip or the open list.
    fn covers(&self, point: Vec2) -> bool {
        self.chip_rect.get().contains(point) || (self.open && self.panel.get().contains(point))
    }

    pub(super) fn replying(&self) -> bool {
        self.open && self.reply.is_some()
    }

    fn hide(&self) {
        self.hits.borrow_mut().clear();
        self.chip_rect.set(Rect::ZERO);
        self.panel.set(Rect::ZERO);
    }

    fn rebuild(&mut self) {
        self.chip.clear();
        if !self.questions.is_empty() {
            let count = self.questions.len();
            let s = if count == 1 { "" } else { "s" };
            let _ = write!(self.chip, "{count} question{s}");
        }
        if !self.turns.is_empty() {
            if !self.chip.is_empty() {
                self.chip.push_str(" · ");
            }
            let count = self.turns.len();
            let s = if count == 1 { "" } else { "s" };
            let _ = write!(self.chip, "Undo · {count} turn{s}");
        }
        if self.chip.is_empty() {
            self.open = false;
        }
        self.rows.clear();
        if !self.questions.is_empty() {
            self.rows.push(heading("Questions from agents"));
            for q in &self.questions {
                self.rows.push(Row {
                    text: format!("{}:{}  {}", q.name, q.line, q.question),
                    main: Some(TurnHit::Open(q.id)),
                    ..Row::default()
                });
                self.rows.push(Row {
                    buttons: vec![
                        ("Reply", TurnHit::Reply(q.id)),
                        ("No", TurnHit::No(q.id)),
                        ("Yes", TurnHit::Yes(q.id)),
                    ],
                    ..Row::default()
                });
                if let Some((id, typed)) = &self.reply
                    && *id == q.id
                {
                    self.rows.push(Row {
                        indent: INDENT,
                        text: format!("{typed}_"),
                        buttons: vec![("Send", TurnHit::SendReply)],
                        ..Row::default()
                    });
                }
            }
        }
        if !self.turns.is_empty() {
            self.rows.push(heading("Turns you can undo"));
        }
        for turn in &self.turns {
            let count = turn.files.len();
            let s = if count == 1 { "" } else { "s" };
            let open = self.expanded == Some(turn.number);
            let mark = if open { "v" } else { ">" };
            self.rows.push(Row {
                text: format!("{mark} {}  ({count} file{s})", turn.label),
                main: Some(TurnHit::Expand(turn.number)),
                buttons: vec![("Undo turn", TurnHit::UndoTurn(turn.number))],
                ..Row::default()
            });
            if !open {
                continue;
            }
            for (at, file) in turn.files.iter().enumerate() {
                let what = if !file.undoable {
                    " · can't be undone, not recorded"
                } else if file.created {
                    " · new"
                } else if file.deleted {
                    " · deleted"
                } else {
                    ""
                };
                let buttons = if file.undoable {
                    vec![("Revert file", TurnHit::UndoFile(turn.number, at))]
                } else {
                    Vec::new()
                };
                self.rows.push(Row {
                    indent: INDENT,
                    text: format!("{}{what}", file.name),
                    buttons,
                    ..Row::default()
                });
                // with one change, the file's button says it all
                if file.hunks.len() < 2 {
                    continue;
                }
                for (hunk, change) in file.hunks.iter().enumerate() {
                    self.rows.push(Row {
                        indent: INDENT * 2.0,
                        text: format!(
                            "line {}  +{} -{}",
                            change.line, change.added, change.removed
                        ),
                        muted: true,
                        buttons: vec![("Revert", TurnHit::UndoHunk(turn.number, at, hunk))],
                        ..Row::default()
                    });
                }
            }
        }
    }
}

fn heading(text: &str) -> Row {
    Row {
        text: text.to_owned(),
        muted: true,
        ..Row::default()
    }
}

impl AgenticView {
    /// The turns of the chat in front that can still be taken back, newest first.
    pub fn set_turns(&mut self, turns: Vec<TurnSummary>) {
        if self.turns.turns != turns {
            self.turns.turns = turns;
            self.turns.rebuild();
        }
    }

    /// The questions that wait for an answer.
    pub fn set_questions(&mut self, questions: Vec<QuestionRow>) {
        if self.turns.questions == questions {
            return;
        }
        // a new question opens the list, so it isn't missed
        let asked = questions
            .iter()
            .any(|q| !self.turns.questions.iter().any(|old| old.id == q.id));
        self.turns.open |= asked;
        if let Some((id, _)) = &self.turns.reply
            && !questions.iter().any(|q| q.id == *id)
        {
            self.turns.reply = None;
        }
        self.turns.questions = questions;
        self.turns.rebuild();
    }

    pub(super) fn paint_turns(&self, ctx: &mut Paint<'_>, content: Rect) {
        let ribbon = &self.turns;
        ribbon.hide();
        if ribbon.chip.is_empty() || content.width < 160.0 || content.height < 80.0 {
            return;
        }
        let theme = *ctx.theme;
        let px = FONT_PX - 1.0;
        let line = ctx.font.line_height(px);
        let chip_w = (ctx.font.measure(&ribbon.chip, px).x + PAD * 2.0).min(content.width - 24.0);
        let chip = Rect::new(
            content.right() - chip_w - 12.0,
            content.y + 6.0,
            chip_w,
            CHIP_H,
        );
        ribbon.chip_rect.set(chip);
        let lit = ribbon.open || ribbon.hover == Some(TurnHit::Chip);
        ctx.canvas.rounded_rect(
            chip,
            6.0,
            if lit {
                theme.accent_tint()
            } else {
                theme.surface
            },
        );
        text_at(
            ctx,
            &ribbon.chip,
            chip.x + PAD,
            (chip.y + (CHIP_H - line) * 0.5).round(),
            px,
            theme.text,
        );
        ribbon.hits.borrow_mut().push((chip, TurnHit::Chip));
        if !ribbon.open {
            return;
        }
        let width = PANEL_W.min(content.width - 24.0);
        let full = ribbon.rows.len() as f32 * ROW_H + PAD * 2.0;
        let height = full.min((content.height - CHIP_H - 20.0).max(ROW_H + PAD * 2.0));
        ribbon.max_scroll.set((full - height).max(0.0));
        let panel = Rect::new(
            content.right() - width - 12.0,
            chip.bottom() + 4.0,
            width,
            height,
        );
        ribbon.panel.set(panel);
        ctx.canvas.rounded_rect(panel, 8.0, theme.hairline());
        ctx.canvas.rounded_rect(
            Rect::new(panel.x + 1.0, panel.y + 1.0, width - 2.0, height - 2.0),
            7.0,
            theme.surface,
        );
        let scroll = ribbon.scroll.min(ribbon.max_scroll.get());
        let mut y = panel.y + PAD - scroll;
        for row in &ribbon.rows {
            let top = y;
            y += ROW_H;
            // only whole rows, so nothing is drawn outside the panel
            if top < panel.y + 2.0 || y > panel.bottom() - 2.0 {
                continue;
            }
            let mut right = panel.right() - PAD;
            for &(label, hit) in &row.buttons {
                let w = ctx.font.measure(label, px).x + PAD * 1.6;
                let button = Rect::new(right - w, top + 2.0, w, ROW_H - 4.0);
                ctx.canvas.rounded_rect(
                    button,
                    5.0,
                    if ribbon.hover == Some(hit) {
                        theme.accent_tint()
                    } else {
                        theme.hover
                    },
                );
                text_at(
                    ctx,
                    label,
                    button.x + PAD * 0.8,
                    (top + (ROW_H - line) * 0.5).round(),
                    px,
                    theme.text,
                );
                ribbon.hits.borrow_mut().push((button, hit));
                right = button.x - 6.0;
            }
            let x = panel.x + PAD + row.indent;
            let room = (right - x).max(0.0);
            let colour = if row.muted {
                theme.muted
            } else if row.main.is_some() && ribbon.hover == row.main {
                theme.accent_text()
            } else {
                theme.text
            };
            let ty = (top + (ROW_H - line) * 0.5).round();
            if ctx.font.measure(&row.text, px).x <= room {
                text_at(ctx, &row.text, x, ty, px, colour);
            } else {
                let short = fit(ctx.font, &row.text, px, room);
                text_at(ctx, &short, x, ty, px, colour);
            }
            if let Some(hit) = row.main {
                ribbon
                    .hits
                    .borrow_mut()
                    .push((Rect::new(x, top, room, ROW_H), hit));
            }
        }
    }

    /// Whether the chip or its list took the event.
    pub(super) fn turns_event(&mut self, ctx: &mut EventCtx, event: &Event) -> bool {
        // nothing to show, or not painted because a dialog is up
        if self.turns.chip.is_empty() || self.turns.chip_rect.get().width <= 0.0 {
            return false;
        }
        match &event.event {
            InputEvent::Pointer(pointer)
                if pointer.phase == Phase::Down && pointer.button == MouseButton::Left =>
            {
                if !self.turns.covers(pointer.position) {
                    // a click elsewhere closes the list and still does what it would
                    if self.turns.open {
                        self.turns.open = false;
                        ctx.redraw();
                    }
                    return false;
                }
                ctx.focus();
                ctx.consume();
                if let Some(hit) = self.turns.hit_at(pointer.position) {
                    self.turns_press(hit);
                }
                ctx.redraw();
                true
            }
            InputEvent::MouseMotion(_) => {
                self.turns_hover(ctx, event.mouse);
                false
            }
            InputEvent::Pointer(pointer) if pointer.phase == Phase::Move => {
                self.turns_hover(ctx, pointer.position);
                false
            }
            InputEvent::Scroll(scroll)
                if self.turns.open && self.turns.panel.get().contains(event.mouse) =>
            {
                let delta = if scroll.unit == ScrollUnit::Lines {
                    scroll.delta.y * ROW_H * 3.0
                } else {
                    scroll.pixels(self.turns.panel.get().size()).y
                };
                let max = self.turns.max_scroll.get();
                self.turns.scroll = (self.turns.scroll.min(max) - delta).clamp(0.0, max);
                ctx.consume();
                ctx.redraw();
                true
            }
            InputEvent::Key {
                key, down: true, ..
            } if self.turns.open && (self.turns.reply.is_some() || *key == Key::Escape) => {
                match *key {
                    Key::Enter | Key::KeypadEnter => self.turns_press(TurnHit::SendReply),
                    Key::Backspace => {
                        if let Some((_, typed)) = &mut self.turns.reply {
                            typed.pop();
                        }
                        self.turns.rebuild();
                    }
                    Key::Escape => {
                        if self.turns.reply.take().is_none() {
                            self.turns.open = false;
                        }
                        self.turns.rebuild();
                    }
                    _ => {}
                }
                ctx.consume();
                ctx.redraw();
                true
            }
            InputEvent::Text(text) | InputEvent::Paste(text) if self.turns.replying() => {
                if let Some((_, typed)) = &mut self.turns.reply {
                    let room = MOST_REPLY.saturating_sub(typed.chars().count());
                    typed.extend(text.chars().filter(|c| !c.is_control()).take(room));
                }
                self.turns.rebuild();
                ctx.consume();
                ctx.redraw();
                true
            }
            _ => false,
        }
    }

    fn turns_hover(&mut self, ctx: &mut EventCtx, point: Vec2) {
        let hover = self.turns.hit_at(point);
        if hover != self.turns.hover {
            self.turns.hover = hover;
            ctx.redraw();
        }
    }

    fn turns_press(&mut self, hit: TurnHit) {
        match hit {
            TurnHit::Chip => self.turns.open = !self.turns.open,
            TurnHit::Expand(turn) => {
                self.turns.expanded = (self.turns.expanded != Some(turn)).then_some(turn);
            }
            TurnHit::UndoTurn(turn) => self.events.push(AgenticEvent::UndoTurn(turn)),
            TurnHit::UndoFile(turn, file) => {
                self.events.push(AgenticEvent::UndoFile { turn, file });
            }
            TurnHit::UndoHunk(turn, file, hunk) => {
                self.events
                    .push(AgenticEvent::UndoHunk { turn, file, hunk });
            }
            TurnHit::Yes(id) | TurnHit::No(id) => {
                let answer = if matches!(hit, TurnHit::Yes(_)) {
                    "Yes"
                } else {
                    "No"
                };
                self.events.push(AgenticEvent::AnswerQuestion {
                    id,
                    answer: answer.to_owned(),
                });
            }
            TurnHit::Reply(id) => self.turns.reply = Some((id, String::new())),
            TurnHit::SendReply => {
                if let Some((id, typed)) = self.turns.reply.take() {
                    let answer = typed.trim().to_owned();
                    if answer.is_empty() {
                        self.turns.reply = Some((id, typed));
                    } else {
                        self.events
                            .push(AgenticEvent::AnswerQuestion { id, answer });
                    }
                }
            }
            TurnHit::Open(id) => self.events.push(AgenticEvent::OpenQuestion(id)),
        }
        self.turns.rebuild();
    }

    /// Whether the pointer is over the chip or its list: `Some(true)` on something to click.
    pub(super) fn turns_cursor(&self, point: Vec2) -> Option<bool> {
        self.turns
            .covers(point)
            .then(|| self.turns.hit_at(point).is_some())
    }
}
