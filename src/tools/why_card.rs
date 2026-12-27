//! What lies over the code while a program is looked into: the values beside the lines can be pressed, the card says which
//! statement gave a value what it holds, and the margin has the marks of the tests that ran.

use std::sync::LazyLock;

use glam::Vec2;
use horizon_core::Rect;
use horizon_graphics::Font;
use horizon_input::{Event, InputEvent, Key, MouseButton, Phase};
use horizon_syntax::{Highlighter, Language, SyntaxSpan};
use horizon_ui::look::parts::{self, Face, Variant};
use horizon_ui::look::{Icon, State, corner, height, space, text};
use horizon_ui::theme::Elevation;
use horizon_ui::{Cursor, EventCtx, Paint, Widget};

use crate::settings::keys_shown;
use crate::tools::debug::{DebugManager, WhyOutcome, shown_value};

static WORDS: LazyLock<Font> = LazyLock::new(Font::ui);

const CARD_W: f32 = 460.0;
const ROW_H: f32 = height::BADGE + space::NEAR;
/// So many lines of a reason are shown.
const MOST_LINES: usize = 4;

/// Where a value is written beside the code, in the coordinates of the editor's area.
#[derive(Debug, Clone, PartialEq)]
pub struct ValueZone {
    pub rect: Rect,
    pub name: String,
}

/// The mark of a test that ran, in the margin beside its header.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TestDot {
    /// The middle of the mark, in the coordinates of the editor's area.
    pub at: Vec2,
    pub passed: bool,
}

impl TestDot {
    const PX: f32 = text::SMALL;

    /// The same as in the Test Explorer, a shape as well as a color for those who don't tell green from red.
    fn icon(self) -> Option<char> {
        crate::theme::Theme::codicon(if self.passed { "pass" } else { "error" })
    }
}

/// What the [`CausalLayer`] asks of the host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CausalAction {
    Ask(String),
    /// The write before the one shown.
    Earlier,
    /// Go back to the statement that is shown.
    Jump,
    Close,
    Pin(String),
}

/// What can be pressed on the card.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Part {
    /// The statement itself goes there as well as the button.
    Statement,
    Go,
    Earlier,
    Pin,
    Close,
}

/// The statement that wrote a value.
#[derive(Debug, Clone, Default)]
struct Written {
    code: String,
    spans: Vec<SyntaxSpan>,
    value: String,
    /// What the value was until then.
    before: String,
}

/// The words of the card, made once when the answer changes.
#[derive(Debug, Clone, Default)]
struct WhyCard {
    name: String,
    title: String,
    place: String,
    /// Why there is no statement to show.
    reason: String,
    written: Option<Written>,
}

impl WhyCard {
    fn of(debug: &DebugManager) -> Option<Self> {
        let why = debug.why()?;
        let name = why.name.clone();
        let card = match &why.outcome {
            WhyOutcome::Asking => {
                Self { title: format!("Why is {name} like this?"), reason: "Looking back...".to_owned(), ..Self::default() }
            }
            WhyOutcome::NotFound(reason) => {
                Self { title: format!("Nothing wrote {name}"), reason: reason.clone(), ..Self::default() }
            }
            WhyOutcome::Found(write) => {
                let value = shown_value(&write.new_value, None).to_owned();
                let is = if why.depth == 0 { "is" } else { "was" };
                let mut place = format!("line {}", write.line + 1);
                let here = debug.active_location();
                if here.is_none_or(|here| here.path.file_name() != write.path.file_name())
                    && let Some(file) = write.path.file_name()
                {
                    place = format!("{}, {place}", file.to_string_lossy());
                }
                if let Some(tick) = write.tick {
                    place.push_str(&format!(", tick {tick}"));
                }
                let code = if write.statement.is_empty() { name.clone() } else { write.statement.clone() };
                let found = Highlighter::new(Language::Hidl).highlight(&code);
                let spans = found.line(0).map_or_else(Vec::new, <[SyntaxSpan]>::to_vec);
                let before = shown_value(&write.old_value, None).to_owned();
                Self {
                    title: format!("Why {is} {name} {value}?"),
                    place,
                    written: Some(Written { code, spans, value, before }),
                    ..Self::default()
                }
            }
        };
        Some(Self { name, ..card })
    }
}

/// Where everything on the card is.
struct Places {
    card: Rect,
    /// The statement with its value, or the lines of the reason.
    rows: Vec<Rect>,
    /// The line above the buttons, and the room of what stands beside them.
    foot: Rect,
    parts: Vec<(Part, Rect)>,
}

/// A clear layer over the code. The pointer goes through it everywhere except on the values beside the code and the card
/// that says why a value holds what it holds.
pub struct CausalLayer {
    code: Font,
    zones: Vec<ValueZone>,
    dots: Vec<TestDot>,
    card: Option<WhyCard>,
    anchor: Vec2,
    over: Option<Part>,
    actions: Vec<CausalAction>,
}

impl CausalLayer {
    pub fn new(code: Font) -> Self {
        Self {
            code,
            zones: Vec::new(),
            dots: Vec::new(),
            card: None,
            anchor: Vec2::ZERO,
            over: None,
            actions: Vec::new(),
        }
    }

    pub fn set_code_font(&mut self, code: Font) {
        self.code = code;
    }

    pub fn has_card(&self) -> bool {
        self.card.is_some()
    }

    /// Whether there is anything to draw or to press.
    pub fn is_empty(&self) -> bool {
        self.zones.is_empty() && self.dots.is_empty() && self.card.is_none()
    }

    pub fn has_actions(&self) -> bool {
        !self.actions.is_empty()
    }

    /// Takes over the places of the test marks in the margin.
    pub fn set_dots(&mut self, dots: Vec<TestDot>) {
        self.dots = dots;
    }

    pub fn drain_actions(&mut self) -> Vec<CausalAction> {
        std::mem::take(&mut self.actions)
    }

    /// Takes over the places of the values beside the code.
    pub fn set_zones(&mut self, zones: Vec<ValueZone>) {
        self.zones = zones;
    }

    pub fn zones(&self) -> &[ValueZone] {
        &self.zones
    }

    /// Copies the open question. Call when it changed.
    pub fn sync(&mut self, debug: &DebugManager) {
        self.card = WhyCard::of(debug);
        self.over = None;
    }

    /// Where the card opens: by the value that was pressed.
    pub fn set_anchor(&mut self, anchor: Vec2) {
        self.anchor = anchor;
    }

    pub fn anchor(&self) -> Vec2 {
        self.anchor
    }

    fn reason_lines(&self, width: f32) -> usize {
        let reason = self.card.as_ref().map_or("", |card| &card.reason);
        WORDS.wrap(reason, text::SIDE, width).len().clamp(1, MOST_LINES)
    }

    fn places(&self, bounds: Rect) -> Option<Places> {
        let why = self.card.as_ref()?;
        let edge = space::INNER;
        let width = CARD_W.min((bounds.width - edge * 2.0).max(200.0));
        let inside = width - space::EDGE * 2.0;
        let rows = if why.written.is_some() { 1 } else { self.reason_lines(inside) };
        let high = height::HEAD + rows as f32 * ROW_H + space::INNER + height::HEAD;
        let x = (self.anchor.x - 40.0).clamp(bounds.x + edge, (bounds.right() - width - edge).max(bounds.x + edge));
        let below = self.anchor.y + space::NEAR;
        let y = if below + high <= bounds.bottom() - edge {
            below.max(bounds.y + edge)
        } else {
            (self.anchor.y - high - space::APART).max(bounds.y + edge)
        };
        let card = Rect::new(x.round(), y.round(), width, high);

        let row = |at: usize| Rect::new(card.x + space::EDGE, card.y + height::HEAD + at as f32 * ROW_H, inside, ROW_H);
        let rows: Vec<Rect> = (0..rows).map(row).collect();
        let foot_y = card.bottom() - height::HEAD;
        let mut parts = Vec::new();
        if why.written.is_some() {
            parts.push((Part::Statement, rows[0].expand(space::NEAR).inset(horizon_core::Insets::symmetric(0.0, space::NEAR))));
        }
        let middle = |high: f32, from: f32| from + (height::HEAD - high) * 0.5;
        let side = height::CHIP;
        parts.push((Part::Close, Rect::new(card.right() - space::INNER - side, middle(side, card.y), side, side)));
        let mut x = card.x + space::GAP;
        for part in [Part::Go, Part::Earlier, Part::Pin] {
            let (face, variant) = part.face();
            let wide = parts::button_width(&WORDS, face, variant);
            parts.push((part, Rect::new(x, middle(height::BUTTON, foot_y), wide, height::BUTTON)));
            x += wide + space::NEAR;
        }
        let foot = Rect::new(x, foot_y, (card.right() - space::EDGE - x).max(0.0), height::HEAD);
        Some(Places { card, rows, foot, parts })
    }

    fn can(&self, part: Part) -> bool {
        let has_statement = self.card.as_ref().is_some_and(|card| card.written.is_some());
        has_statement || matches!(part, Part::Pin | Part::Close)
    }

    fn part_at(&self, bounds: Rect, point: Vec2) -> Option<Part> {
        let places = self.places(bounds)?;
        let part = places.parts.into_iter().find(|(_, area)| area.contains(point)).map(|(part, _)| part);
        part.filter(|part| self.can(*part))
    }

    fn press(&mut self, part: Part) {
        let action = match part {
            Part::Statement | Part::Go => CausalAction::Jump,
            Part::Earlier => CausalAction::Earlier,
            Part::Pin => match &self.card {
                Some(card) => CausalAction::Pin(card.name.clone()),
                None => return,
            },
            Part::Close => CausalAction::Close,
        };
        self.actions.push(action);
    }

    fn paint_card(&self, ctx: &mut Paint<'_>, why: &WhyCard, places: &Places) {
        let (t, card) = (ctx.theme, places.card);
        parts::lifted(ctx.canvas, t, card, t.radius(corner::FLOAT), t.popup(), Elevation::E2);
        let state = |part: Part| State::over(self.over == Some(part) && ctx.hovered).unless_off(!self.can(part));
        for &(part, area) in &places.parts {
            if part == Part::Statement {
                let glow = if state(part) == State::Over { 1.0 } else { 0.0 };
                parts::row(ctx.canvas, t, area, false, glow);
            } else {
                let (face, variant) = part.face();
                parts::button(ctx.canvas, &WORDS, t, area, face, variant, state(part));
            }
        }
        let end = places.parts.iter().find(|(part, _)| *part == Part::Close).map_or(card.right(), |(_, area)| area.x);
        let mut head = Rect::new(card.x + space::EDGE, card.y, (end - space::NEAR - card.x - space::EDGE).max(0.0), height::HEAD);
        let from = parts::word_at_end(ctx.canvas, &WORDS, head, &why.place, text::SIDE, t.quiet());
        head.width = (from - space::GAP - head.x).max(0.0);
        parts::word(ctx.canvas, parts::bold(), head, &why.title, text::NAME, t.ink());

        parts::rule(ctx.canvas, t, card.x, places.foot.y, card.width);
        let Some(written) = &why.written else {
            let lines = WORDS.wrap(&why.reason, text::SIDE, places.rows[0].width);
            for (area, line) in places.rows.iter().zip(lines) {
                parts::word(ctx.canvas, &WORDS, *area, why.reason[line].trim(), text::SIDE, t.quiet());
            }
            return;
        };
        let mut row = places.rows[0];
        let from = parts::word_at_end(ctx.canvas, &self.code, row, &written.value, text::SIDE, t.held());
        row.width = (from - space::GAP - row.x).max(0.0);
        parts::code(ctx.canvas, &self.code, t, row, &written.code, &written.spans, text::SIDE);
        if !written.before.is_empty() {
            let says = format!("before that {}", written.before);
            parts::word_at_end(ctx.canvas, &WORDS, places.foot, &says, text::SIDE, t.quiet());
        }
    }
}

impl Part {
    fn face(self) -> (Face<'static>, Variant) {
        match self {
            Self::Statement => (Face::text(""), Variant::Ghost),
            Self::Go => (Face::text("Go There").with_keys("Enter"), Variant::Secondary),
            Self::Earlier => (Face::text("Earlier").with_keys("\u{2190}"), Variant::Secondary),
            Self::Pin => (Face::text("Pin Graph"), Variant::Secondary),
            Self::Close => (Face::icon(Icon::CLOSE), Variant::Ghost),
        }
    }

    const fn tip(self) -> &'static str {
        match self {
            Self::Statement | Self::Go => "Go back to the moment this statement ran",
            Self::Earlier => "Which statement wrote it before that",
            Self::Pin => "Draw it over time below the code",
            Self::Close => "Close (Escape)",
        }
    }
}

impl Widget for CausalLayer {
    fn measure(&self, _font: &Font, available: Vec2) -> Vec2 {
        available
    }

    fn visual_outset(&self) -> f32 {
        Elevation::E2.outset()
    }

    fn focusable(&self) -> bool {
        self.card.is_some()
    }

    fn contains_hit_point(&self, bounds: Rect, _font: &Font, point: Vec2) -> bool {
        self.zones.iter().any(|zone| zone.rect.contains(point))
            || self.places(bounds).is_some_and(|places| places.card.contains(point))
    }

    fn cursor(&self, bounds: Rect, point: Vec2) -> Option<Cursor> {
        let is_on_card = self.places(bounds).is_some_and(|places| places.card.contains(point));
        let can_press = if is_on_card {
            self.part_at(bounds, point).is_some()
        } else {
            self.zones.iter().any(|zone| zone.rect.contains(point))
        };
        can_press.then_some(Cursor::Pointer)
    }

    fn tooltip_at(&self, bounds: Rect, point: Vec2) -> Option<String> {
        if self.places(bounds).is_some_and(|places| places.card.contains(point)) {
            return self.part_at(bounds, point).map(|part| keys_shown(part.tip()));
        }
        let zone = self.zones.iter().find(|zone| zone.rect.contains(point))?;
        Some(format!("Why is {} like this?", zone.name))
    }

    fn paint(&self, ctx: &mut Paint<'_>) {
        // The font of the code has no check mark, so these are icons.
        let icons = (!self.dots.is_empty()).then(Font::icons);
        for (dot, icons) in self.dots.iter().zip(icons.iter().cycle()) {
            let Some(icon) = dot.icon() else { continue };
            let mut buffer = [0; 4];
            let icon: &str = icon.encode_utf8(&mut buffer);
            let size = Vec2::new(icons.measure(icon, TestDot::PX).x, icons.line_height(TestDot::PX));
            let color = if dot.passed { ctx.theme.go() } else { ctx.theme.wrong() };
            ctx.canvas.text(icons, icon, (dot.at - size * 0.5).round(), TestDot::PX, color);
        }
        if let (Some(why), Some(places)) = (&self.card, self.places(ctx.bounds)) {
            self.paint_card(ctx, why, &places);
        }
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) {
        let bounds = ctx.bounds;
        match &event.event {
            InputEvent::MouseMotion(point) => {
                let over = self.part_at(bounds, *point);
                if over != self.over {
                    self.over = over;
                    ctx.redraw();
                }
            }
            InputEvent::Pointer(press) if press.phase == Phase::Down && press.button == MouseButton::Left => {
                let at = press.position;
                if self.places(bounds).is_some_and(|places| places.card.contains(at)) {
                    if let Some(part) = self.part_at(bounds, at) {
                        self.press(part);
                    }
                } else if let Some(zone) = self.zones.iter().find(|zone| zone.rect.contains(at)) {
                    // Pressing the value that is shown goes one write further back.
                    let is_shown = |card: &WhyCard| card.written.is_some() && card.name == zone.name;
                    self.actions.push(if self.card.as_ref().is_some_and(is_shown) {
                        CausalAction::Earlier
                    } else {
                        self.anchor = Vec2::new(zone.rect.x, zone.rect.bottom());
                        CausalAction::Ask(zone.name.clone())
                    });
                } else {
                    return;
                }
                ctx.focus();
                ctx.consume();
                ctx.redraw();
            }
            InputEvent::Key { key, down: true, .. } if self.card.is_some() => {
                let part = match key {
                    Key::Enter | Key::KeypadEnter => Part::Go,
                    Key::Left => Part::Earlier,
                    Key::Escape => Part::Close,
                    _ => return,
                };
                if !self.can(part) {
                    return;
                }
                if part == Part::Close {
                    ctx.blur();
                }
                self.press(part);
                ctx.consume();
                ctx.redraw();
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use horizon_graphics::Canvas;
    use horizon_input::InputState;
    use horizon_layout::{Fill, Style};
    use horizon_ui::Ui;

    use super::*;

    const BOUNDS: Rect = Rect::new(0.0, 0.0, 800.0, 600.0);

    #[test]
    fn the_marks_of_tests_are_icons_of_two_shapes() {
        let [passed, failed] = [true, false].map(|passed| TestDot { at: Vec2::ZERO, passed }.icon());
        assert!(passed.is_some() && failed.is_some() && passed != failed);
    }

    fn card(has_statement: bool) -> WhyCard {
        let written = Written { code: "vy = 7.0;".into(), value: "7".into(), before: "0".into(), ..Written::default() };
        WhyCard { name: "vy".into(), title: "Why is vy 7?".into(), written: has_statement.then_some(written), ..WhyCard::default() }
    }

    #[test]
    fn the_card_goes_back_step_by_step_and_lets_the_code_be_pressed_beside_it() {
        let mut ui = Ui::new();
        let mut layer = CausalLayer::new(Font::mono());
        layer.card = Some(card(true));
        layer.set_anchor(Vec2::new(300.0, 200.0));
        let id = ui.add(layer);
        ui.set_style(id, Style { fill: Fill::Both, ..Style::default() });
        let mut input = InputState::default();
        let mut time = 0.0;
        let mut press = |ui: &mut Ui, at: Vec2| {
            for event in [InputEvent::moved(at), InputEvent::mouse(MouseButton::Left, true, at), InputEvent::mouse(MouseButton::Left, false, at)] {
                time += 1.0;
                input.push_at(time, event);
                ui.update(&input, BOUNDS, 0.02);
                input.end_frame();
                ui.draw(&mut Canvas::new(), 1.0);
            }
            ui.get_mut::<CausalLayer>(id).expect("the layer").drain_actions()
        };
        let place = |ui: &Ui, wanted: Part| {
            let places = ui.get::<CausalLayer>(id).and_then(|layer| layer.places(BOUNDS)).expect("the card");
            places.parts.iter().find(|(part, _)| *part == wanted).expect("a part").1.center()
        };
        for (part, action) in [
            (Part::Statement, CausalAction::Jump),
            (Part::Go, CausalAction::Jump),
            (Part::Earlier, CausalAction::Earlier),
            (Part::Pin, CausalAction::Pin("vy".into())),
            (Part::Close, CausalAction::Close),
        ] {
            let at = place(&ui, part);
            assert_eq!(press(&mut ui, at), [action]);
        }
        assert_eq!(ui.hit_test(Vec2::new(20.0, 20.0)), None, "the layer takes the code's pointer");

        ui.get_mut::<CausalLayer>(id).expect("the layer").card = Some(card(false));
        let at = place(&ui, Part::Earlier);
        assert!(press(&mut ui, at).is_empty(), "there is nothing before what nobody wrote");
    }
}
