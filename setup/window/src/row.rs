//! A line of the installer: something to choose, a module, a step or a switch. All of them say what it is at the left and how large it is or how
//! far it has come at the right.

use horizon::core::{Color, Rect};
use horizon::glam::{Vec2, vec2};
use horizon::graphics::Font;
use horizon::input::{Event, InputEvent, Key, MouseButton, Phase};
use horizon::ui::accessibility::{AccessNode, Role};
use horizon::ui::dialogs::wrap_lines;
use horizon::ui::look::{Icon, State, corner, icon, parts, text};
use horizon::ui::theme::Tone;
use horizon::ui::{Action, Cursor, EventCtx, Paint, Widget};

/// How high a line of the text below the name is.
const NOTE: f32 = 18.0;
const NAME: f32 = 20.0;
/// The room of a size.
const COLUMN: f32 = 78.0;
const BETWEEN: f32 = 12.0;

/// What stands in front of the name.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mark {
    #[default]
    Nothing,
    /// One of several.
    Radio(bool),
    Check(bool),
    /// Always chosen.
    Fixed,
    /// A switch, which stands at the right end.
    Switch(bool),
    /// More is below it, and shown.
    Fold(bool),
    Done,
    Runs,
    Held,
    Failed,
}

/// How much room there is and where things stand.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Kind {
    /// A large choice.
    #[default]
    Choice,
    Module,
    Step,
    Setting,
}

impl Kind {
    /// How far the ground reaches out of the column of the page, so that the texts still stand below each other.
    pub const fn reach(self) -> f32 {
        match self {
            Self::Choice => 14.0,
            Self::Module => 10.0,
            Self::Step | Self::Setting => 0.0,
        }
    }

    const fn least(self) -> f32 {
        match self {
            Self::Choice => 62.0,
            Self::Module => 44.0,
            Self::Step => 38.0,
            Self::Setting => 40.0,
        }
    }

    /// Where the name begins.
    const fn indent(self) -> f32 {
        match self {
            Self::Choice => 44.0,
            Self::Module => 50.0,
            Self::Step => 30.0,
            Self::Setting => 0.0,
        }
    }
}

/// See the module.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Row {
    pub kind: Kind,
    pub mark: Mark,
    pub name: String,
    /// A word behind the name.
    pub tag: String,
    pub note: String,
    pub tone: Tone,
    /// The sizes of a module, or the state of a step.
    pub right: Vec<String>,
    /// The color of this module in the download chart, if there is one.
    pub share_color: Option<Color>,
    /// What stands below the size of a choice.
    pub under: String,
    /// It is chosen or will change.
    pub is_lit: bool,
    /// It can be pressed.
    pub is_live: bool,
    /// How far a step has come.
    pub share: Option<f32>,
    /// What a button beside it takes away from its room.
    pub beside: f32,
    is_over: bool,
    is_held: bool,
}

impl Row {
    pub fn new(kind: Kind, mark: Mark, name: impl Into<String>) -> Self {
        Self { kind, mark, name: name.into(), ..Self::default() }
    }

    pub fn note(mut self, note: impl Into<String>) -> Self {
        self.note = note.into();
        self
    }

    pub fn toned(mut self, tone: Tone) -> Self {
        self.tone = tone;
        self
    }

    pub fn tag(mut self, tag: &str) -> Self {
        self.tag = tag.into();
        self
    }

    pub fn right<const N: usize>(mut self, right: [String; N]) -> Self {
        self.right = right.into();
        self
    }

    pub fn under(mut self, under: impl Into<String>) -> Self {
        self.under = under.into();
        self
    }

    pub fn lit(mut self, is_lit: bool) -> Self {
        self.is_lit = is_lit;
        self
    }

    pub fn live(mut self, is_live: bool) -> Self {
        self.is_live = is_live;
        self
    }

    /// The room that the right side takes.
    fn right_side(&self) -> f32 {
        match self.kind {
            Kind::Choice if self.right.is_empty() => 0.0,
            Kind::Choice => 130.0,
            Kind::Module => (COLUMN + BETWEEN) * self.right.len() as f32,
            Kind::Step => self.state(),
            Kind::Setting if matches!(self.mark, Mark::Switch(_)) => 50.0,
            Kind::Setting => self.beside,
        }
    }

    /// The room for the state of a step. What is folded away has no name of a module before it and says more.
    fn state(&self) -> f32 {
        if matches!(self.mark, Mark::Fold(_)) { 300.0 } else { 150.0 }
    }

    fn notes(&self, wide: f32) -> Vec<String> {
        let room = wide - self.kind.indent() - self.kind.reach();
        let room = if self.kind == Kind::Module { room } else { room - self.right_side() };
        if self.note.is_empty() { Vec::new() } else { wrap_lines(&Font::ui(), &self.note, text::SIDE, room) }
    }

    /// How high it is with this width, its ground included.
    pub fn height(&self, wide: f32) -> f32 {
        let notes = self.notes(wide).len() as f32 * NOTE;
        let edge = match self.kind {
            Kind::Module => 4.0,
            Kind::Setting => 5.0,
            _ => 7.0,
        };
        (NAME + notes + edge * 2.0).max(self.kind.least())
    }

    fn paint_mark(&self, ctx: &mut Paint<'_>, state: State) {
        let (t, area) = (ctx.theme, ctx.bounds);
        let x = area.x + self.kind.reach();
        let square = |side: f32| Rect::new(x, area.center().y - side * 0.5, side, side);
        let mut sign = |icon: Icon, ink: Color| parts::sign(ctx.canvas, square(16.0), icon, 16.0, ink);
        match self.mark {
            Mark::Nothing => {}
            Mark::Done => sign(Icon::CHECK, t.go()),
            Mark::Runs => sign(Icon::ARROW_DOWN, t.accent),
            Mark::Held => sign(Icon::PAUSE, t.held()),
            Mark::Failed => sign(Icon::ERROR, t.wrong()),
            Mark::Fold(is_open) => sign(if is_open { Icon::DOWN } else { Icon::RIGHT }, t.quiet()),
            Mark::Radio(is_on) => parts::tick(ctx.canvas, t, square(16.0), true, is_on, state),
            Mark::Check(is_on) => parts::tick(ctx.canvas, t, square(18.0), false, is_on, state),
            Mark::Fixed => {
                // It can't be changed, and the sign can still be seen.
                let area = square(18.0);
                ctx.canvas.rounded_rect(area, t.radius(corner::FIELD), t.filled());
                parts::sign(ctx.canvas, area, Icon::CHECK, icon::ARROW, t.quiet());
            }
            Mark::Switch(is_on) => drop(parts::switch(ctx.canvas, t, area, Some(is_on), state)),
        }
    }

    fn paint_right(&self, ctx: &mut Paint<'_>, name_y: f32) {
        let (t, font, area) = (ctx.theme, ctx.font, ctx.bounds);
        let end = area.right() - self.kind.reach();
        match self.kind {
            Kind::Choice => {
                let Some(size) = self.right.first() else { return };
                let half = Rect::new(end - 130.0, area.center().y - NAME, 130.0, NAME);
                parts::word_at_end(ctx.canvas, font, half, size, 15.0, t.ink());
                parts::word_at_end(ctx.canvas, font, half.translate(vec2(0.0, NAME)), &self.under, text::SIDE, t.quiet());
            }
            Kind::Module => {
                for (at, size) in self.right.iter().rev().enumerate() {
                    let column = Rect::new(end - COLUMN - at as f32 * (COLUMN + BETWEEN), name_y, COLUMN, NAME);
                    parts::word_at_end(ctx.canvas, font, column, size, text::NAME, if at == 0 { t.quiet() } else { t.ink() });
                }
            }
            Kind::Step | Kind::Setting => {
                let room = Rect::new(end - self.state(), area.y, self.state(), area.height);
                let ink = if self.mark == Mark::Failed { t.wrong() } else { t.quiet() };
                if let Some(said) = self.right.first() {
                    parts::word_at_end(ctx.canvas, font, room, said, text::SIDE, ink);
                }
                if let Some(share) = self.share {
                    let track = Rect::new(area.x + 210.0, area.center().y - 3.0, end - 150.0 - area.x - 210.0, 6.0);
                    ctx.canvas.rounded_rect(track, 3.0, t.field());
                    let done = (track.width * share.clamp(0.0, 1.0)).max(track.height);
                    ctx.canvas.rounded_rect(Rect::new(track.x, track.y, done, track.height), 3.0, if self.mark == Mark::Held { t.held() } else { t.accent });
                }
            }
        }
    }
}

impl Widget for Row {
    fn measure(&self, _font: &Font, available: Vec2) -> Vec2 {
        vec2(available.x, self.height(available.x))
    }

    fn access_node(&self, bounds: Rect) -> Option<AccessNode> {
        let role = match self.mark {
            Mark::Radio(_) => Role::RadioButton,
            Mark::Check(_) | Mark::Fixed => Role::CheckBox,
            Mark::Switch(_) => Role::Switch,
            Mark::Fold(_) => Role::Button,
            _ if self.is_live => Role::Button,
            _ => Role::Label,
        };
        let state = match self.mark {
            Mark::Done => "done",
            Mark::Failed => "failed",
            Mark::Held => "waiting",
            _ => "",
        };
        let value: Vec<&str> = self.right.iter().map(String::as_str).chain([self.under.as_str(), state]).filter(|said| !said.is_empty()).collect();
        let node = AccessNode::new(role, &self.name, bounds).with_value(value.join(", ")).describing(&self.note);
        Some(match self.mark {
            Mark::Radio(is_on) | Mark::Check(is_on) | Mark::Switch(is_on) => node.checked(is_on),
            Mark::Fixed => node.checked(true).disabled(true),
            Mark::Fold(is_open) => node.expanded(Some(is_open)),
            _ => node,
        })
    }

    fn focusable(&self) -> bool {
        self.is_live
    }

    fn hit_test_visible(&self) -> bool {
        self.is_live
    }

    fn cursor(&self, _bounds: Rect, _point: Vec2) -> Option<Cursor> {
        self.is_live.then_some(Cursor::Pointer)
    }

    fn paint(&self, ctx: &mut Paint<'_>) {
        let (t, area) = (ctx.theme, ctx.bounds);
        let state = State::over(self.is_live && self.is_over && ctx.hovered);
        let has_ground = matches!(self.kind, Kind::Choice | Kind::Module);
        let radius = t.radius(corner::BUTTON);
        if self.is_lit && has_ground {
            // Softer than a chosen line of a list, as these are much larger.
            // The canvas mixes light and not numbers, so this little is what 15 % is in the drawings.
            ctx.canvas.rounded_rect(area, radius, t.accent.with_alpha(0.05));
        } else if state == State::Over && has_ground {
            ctx.canvas.rounded_rect(area, radius, t.ink().with_alpha(0.01));
        }
        self.paint_mark(ctx, state);
        let x = area.x + self.kind.indent();
        let notes = self.notes(area.width);
        let end = area.right() - self.kind.reach() - self.right_side();
        let mut line = Rect::new(x, area.center().y - (NAME + notes.len() as f32 * NOTE) * 0.5, (end - x).max(0.0), NAME);
        self.paint_right(ctx, line.y);
        if let Some(color) = self.share_color {
            ctx.canvas.rounded_rect(Rect::new(x - 14.0, line.center().y - 3.0, 6.0, 6.0), 1.0, color);
        }
        let waits = self.kind == Kind::Step && self.mark == Mark::Nothing;
        let ink = if waits { t.quiet() } else { t.ink() };
        let (font, px) = match self.kind {
            Kind::Choice => (parts::bold(), 15.0),
            Kind::Module => (parts::bold(), text::NAME),
            Kind::Step | Kind::Setting => (ctx.font, text::NAME),
        };
        let after = parts::word(ctx.canvas, font, line, &self.name, px, ink);
        parts::word(ctx.canvas, ctx.font, Rect::new(after + 6.0, line.y, (end - after - 6.0).max(0.0), NAME), &self.tag, text::SIDE, t.quiet());
        let note_width = if self.kind == Kind::Module { area.right() - self.kind.reach() - x } else { line.width };
        line = Rect::new(x, line.y + NAME, note_width, NOTE);
        let ink = if self.tone == Tone::Neutral { t.quiet() } else { t.ink_of(self.tone) };
        for said in &notes {
            parts::word(ctx.canvas, ctx.font, line, said, text::SIDE, ink);
            line.y += NOTE;
        }
        if ctx.focus_visible() {
            parts::ring(ctx.canvas, t, area, radius);
        }
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) {
        if !self.is_live {
            return;
        }
        match &event.event {
            InputEvent::Pointer(pointer) => {
                let is_over = ctx.bounds.contains(pointer.position);
                if is_over != self.is_over {
                    self.is_over = is_over;
                    ctx.redraw();
                }
                match pointer.phase {
                    Phase::Down if is_over && pointer.button == MouseButton::Left => {
                        self.is_held = true;
                        ctx.focus();
                        ctx.capture();
                    }
                    Phase::Up | Phase::Cancel if self.is_held => {
                        self.is_held = false;
                        ctx.release();
                        if pointer.phase == Phase::Up && is_over {
                            ctx.emit(Action::Pressed);
                        }
                    }
                    _ => return,
                }
                ctx.consume();
                ctx.redraw();
            }
            // Enter is for the button at the foot of the page.
            InputEvent::Key { key: Key::Space, down: true, .. } if ctx.focused => {
                ctx.emit(Action::Pressed);
                ctx.consume();
                ctx.redraw();
            }
            _ => {}
        }
    }
}

/// What makes the download large. The matching color sits next to each module in the list.
pub struct Shares(pub Vec<(String, u64, Color)>);

impl Shares {
    pub const HEIGHT: f32 = 12.0;

    pub fn segments(&self, area: Rect) -> impl Iterator<Item = (Rect, Color)> + '_ {
        let count = self.0.len() as f32;
        let gap = 2.0_f32.min(area.width / (count * 3.0).max(1.0));
        let least = 4.0_f32.min(area.width / (count * 3.0).max(1.0));
        let room = area.width - (count - 1.0).max(0.0) * gap - count * least;
        let all = self.0.iter().map(|(_, size, _)| size).sum::<u64>().max(1) as f64;
        let mut x = area.x;
        self.0.iter().map(move |(_, size, color)| {
            let wide = least + room * (*size as f64 / all) as f32;
            let rect = Rect::new(x, area.y, wide.min((area.right() - x).max(0.0)), area.height);
            x += wide + gap;
            (rect, *color)
        })
    }
}

impl Widget for Shares {
    fn measure(&self, _font: &Font, available: Vec2) -> Vec2 {
        vec2(available.x, Self::HEIGHT)
    }

    fn hit_test_visible(&self) -> bool {
        false
    }

    fn access_node(&self, bounds: Rect) -> Option<AccessNode> {
        let parts: Vec<_> = self.0.iter().map(|(name, size, _)| format!("{name} {}", hexrs_setup::fault::size(*size))).collect();
        Some(AccessNode::new(Role::Label, parts.join(", "), bounds))
    }

    fn paint(&self, ctx: &mut Paint<'_>) {
        for (rect, color) in self.segments(ctx.bounds) {
            ctx.canvas.rounded_rect(rect, 2.0, color);
        }
    }
}
