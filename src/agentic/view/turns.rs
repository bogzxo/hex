//! The turn-history ribbon and the agents' questions: a chip in the top right of the content, and
//! the list it opens with what can be taken back and what is being asked.
//!
//! The rows are built when something changes, so painting them allocates nothing.

use std::cell::{Cell, RefCell};
use std::fmt::Write as _;

use horizon_ui::look::{State, height, parts, space, text};

use super::{AgenticEvent, AgenticView, Event, EventCtx, InputEvent, Key, MouseButton, Paint, Phase, Rect, ScrollUnit, Vec2};
use crate::agentic::undo::TurnSummary;

const ROW: f32 = height::BUTTON;
/// How wide the list is.
const WIDE: f32 = 460.0;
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
    /// How many steps it stands further in.
    level: u8,
    /// Whether what belongs to it is shown, if something does.
    open: Option<bool>,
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
                        level: 1,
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
            let files = crate::words::counted(turn.files.len() + turn.of_agents, "file");
            let by_agents = match (turn.files.len(), turn.of_agents) {
                (_, 0) => String::new(),
                (0, _) => " by its agents".to_owned(),
                (_, some) => format!(", {some} by its agents"),
            };
            let open = self.expanded == Some(turn.number);
            self.rows.push(Row {
                open: (!turn.files.is_empty()).then_some(open),
                text: format!("{}  ({files}{by_agents})", turn.label),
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
                    level: 1,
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
                        level: 2,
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
        let t = *ctx.theme;
        let font = ctx.font.clone();
        let over = |hit: TurnHit| if ribbon.hover == Some(hit) { State::Over } else { State::Rest };
        let face = parts::Face::text(&ribbon.chip).that_opens();
        let wide = parts::button_width(&font, face, parts::Variant::Secondary).min(content.width - space::EDGE * 2.0);
        let chip = Rect::new(content.right() - wide - space::EDGE, content.y + space::INNER, wide, height::BUTTON);
        ribbon.chip_rect.set(chip);
        let variant = if ribbon.open { parts::Variant::Lit } else { parts::Variant::Secondary };
        parts::button(ctx.canvas, &font, &t, chip, face, variant, over(TurnHit::Chip));
        ribbon.hits.borrow_mut().push((chip, TurnHit::Chip));
        if !ribbon.open {
            return;
        }
        let width = WIDE.min(content.width - space::EDGE * 2.0);
        let full = ribbon.rows.len() as f32 * ROW + space::INNER * 2.0;
        let room = content.bottom() - chip.bottom() - space::TIGHT - space::EDGE;
        let high = full.min(room.max(ROW + space::INNER * 2.0));
        ribbon.max_scroll.set((full - high).max(0.0));
        let panel = Rect::new(content.right() - width - space::EDGE, chip.bottom() + space::TIGHT, width, high);
        ribbon.panel.set(panel);
        parts::popup(ctx.canvas, &t, panel);
        let scroll = ribbon.scroll.min(ribbon.max_scroll.get());
        for (at, row) in ribbon.rows.iter().enumerate() {
            let mut line = Rect::new(panel.x + space::EDGE, panel.y + space::INNER - scroll + at as f32 * ROW, width - space::EDGE * 2.0, ROW);
            // Only whole rows, so nothing is drawn outside the list.
            if line.y < panel.y || line.bottom() > panel.bottom() {
                continue;
            }
            for &(label, hit) in &row.buttons {
                let face = parts::Face::text(label);
                let place = parts::at_end(&mut line, parts::button_width(&font, face, parts::Variant::Secondary));
                let place = Rect::new(place.x, place.y + (ROW - height::CHIP) * 0.5, place.width, height::CHIP);
                parts::button(ctx.canvas, &font, &t, place, face, parts::Variant::Secondary, over(hit));
                ribbon.hits.borrow_mut().push((place, hit));
            }
            let in_by = f32::from(row.level) * space::STEP;
            line = Rect::new(line.x + in_by, line.y, (line.width - in_by).max(0.0), ROW);
            if let Some(hit) = row.main {
                ribbon.hits.borrow_mut().push((line, hit));
            }
            if let Some(is_open) = row.open {
                parts::fold(ctx.canvas, &t, Rect::new(line.x, line.y, space::STEP, ROW), is_open);
                line = Rect::new(line.x + space::STEP, line.y, (line.width - space::STEP).max(0.0), ROW);
            }
            let ink = if row.muted {
                t.quiet()
            } else if row.main.is_some() && ribbon.hover == row.main {
                t.chosen_ink()
            } else {
                t.ink()
            };
            parts::word(ctx.canvas, &font, line, &row.text, text::SIDE, ink);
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
                    scroll.delta.y * ROW * 3.0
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
