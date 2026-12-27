//! A button as a widget of its own, for the parts of the window that aren't drawn by one panel: the title bar, the activity bar,
//! the line with the tabs and the strip of the panel.

use glam::Vec2;
use horizon_core::Rect;
use horizon_graphics::Font;
use horizon_input::{Event, InputEvent, Key, MouseButton, Phase};
use horizon_ui::{Action, Cursor, EventCtx, Paint, Ui, Widget, WidgetId};

use super::parts::{self, Face, Joins, Weight};
use super::{Icon, Look, State, Tone, corner, height, icon, line, space, text, width};

/// What a button looks like.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Shape {
    #[default]
    Usual,
    /// One of the activity bar. The one whose view is open has a line at the edge of the window.
    Rail,
    /// It opens something to type in and looks like it: the words at its left, the keys at its right.
    Field,
    /// A word in a line of others, with what holds behind it, such as "Problems 1".
    Word,
}

#[derive(Clone, Debug, Default)]
pub struct Button {
    icon: Option<Icon>,
    text: String,
    keys: String,
    opens: bool,
    joins: Joins,
    weight: Option<Weight>,
    shape: Shape,
    /// What holds, behind the word or on the icon.
    says: String,
    tone: Tone,
    is_chosen: bool,
    takes_keyboard: bool,
    is_down: bool,
}

impl Button {
    #[must_use]
    pub fn new(text: impl Into<String>) -> Self {
        Self { text: text.into(), ..Self::default() }
    }

    #[must_use]
    pub fn of(icon: Icon) -> Self {
        Self { icon: Some(icon), ..Self::default() }
    }

    #[must_use]
    pub const fn with_icon(mut self, icon: Icon) -> Self {
        self.icon = Some(icon);
        self
    }

    #[must_use]
    pub fn with_keys(mut self, keys: impl Into<String>) -> Self {
        self.keys = keys.into();
        self
    }

    #[must_use]
    pub const fn that_opens(mut self) -> Self {
        self.opens = true;
        self
    }

    #[must_use]
    pub const fn joined(mut self, joins: Joins) -> Self {
        self.joins = joins;
        self
    }

    /// Plain by itself.
    #[must_use]
    pub const fn weighing(mut self, weight: Weight) -> Self {
        self.weight = Some(weight);
        self
    }

    #[must_use]
    pub const fn shaped(mut self, shape: Shape) -> Self {
        self.shape = shape;
        self
    }

    /// Tab stops at it.
    #[must_use]
    pub const fn with_keyboard(mut self) -> Self {
        self.takes_keyboard = true;
        self
    }

    #[must_use]
    pub fn text(&self) -> &str {
        &self.text
    }

    #[must_use]
    pub fn says(&self) -> &str {
        &self.says
    }

    #[must_use]
    pub const fn is_chosen(&self) -> bool {
        self.is_chosen
    }

    pub fn set_icon(&mut self, icon: Icon) {
        self.icon = Some(icon);
    }

    pub fn set_text(&mut self, text: &str) {
        text.clone_into(&mut self.text);
    }

    pub fn set_weight(&mut self, weight: Weight) {
        self.weight = Some(weight);
    }

    fn weight(&self) -> Weight {
        if self.is_chosen { Weight::Chosen } else { self.weight.unwrap_or(Weight::Plain) }
    }

    fn face(&self) -> Face<'_> {
        Face { icon: self.icon, text: &self.text, keys: &self.keys, opens: self.opens, joins: self.joins }
    }

    /// How wide it is with all it has to say.
    #[must_use]
    pub fn width(&self, font: &Font) -> f32 {
        match self.shape {
            Shape::Usual => parts::button_width(font, self.face(), self.weight()),
            Shape::Rail => width::RAIL,
            Shape::Field => {
                let keys = if self.keys.is_empty() { 0.0 } else { keys_width(font, &self.keys) + space::GAP };
                (font.measure(&self.text, text::NAME).x + keys + space::GAP * 2.0).ceil()
            }
            Shape::Word => {
                let says = if self.says.is_empty() { 0.0 } else { font.measure(&self.says, text::SIDE).x + space::NEAR };
                (font.measure(&self.text, text::NAME).x + says + space::GAP * 2.0).ceil()
            }
        }
    }

    fn state(&self, ctx: &Paint<'_>) -> State {
        let is_off = !ctx.enabled;
        let state = if ctx.pressed && self.is_down { State::Pressed } else { State::over(ctx.hovered && !ctx.pressed) };
        state.unless_off(is_off)
    }

    fn paint_rail(&self, ctx: &mut Paint<'_>, state: State) {
        let (t, area) = (ctx.theme, ctx.bounds);
        let ink = if self.is_chosen || state != State::Rest { t.ink() } else { t.quiet() };
        if let Some(sign) = self.icon {
            parts::sign(ctx.canvas, area, sign, icon::RAIL, ink);
        }
        if self.is_chosen {
            let line = Rect::new(area.x, area.y + space::INNER, line::MARK, area.height - space::INNER * 2.0);
            ctx.canvas.rounded_rect(line, line.width * 0.5, t.accent.with_alpha(1.0));
        }
        if !self.says.is_empty() {
            let wide = (ctx.font.measure(&self.says, text::SMALL).x + space::INNER).max(height::BADGE - space::HAIR);
            let high = height::BADGE - space::HAIR;
            let badge = Rect::new(area.right() - wide - space::TIGHT, area.y + space::TIGHT, wide, high);
            ctx.canvas.rounded_rect(badge, high * 0.5, t.filled());
            parts::word_in_middle(ctx.canvas, ctx.font, badge.expand(space::TIGHT), &self.says, text::SMALL, t.ink());
        }
    }

    fn paint_field(&self, ctx: &mut Paint<'_>, state: State) {
        let (t, area) = (ctx.theme, ctx.bounds);
        let fill = if state == State::Rest { t.card() } else { t.filled() };
        ctx.canvas.rounded_rect(area, corner::BUTTON, fill);
        let mut room = Rect::new(area.x + space::GAP, area.y, (area.width - space::GAP * 2.0).max(0.0), area.height);
        if !self.keys.is_empty() {
            let wide = keys_width(ctx.font, &self.keys);
            let keys = Rect::new(area.right() - wide - space::NEAR, area.center().y - height::BADGE * 0.5, wide, height::BADGE);
            // Where there is no room for both the words stay.
            if keys.x > room.x + ctx.font.measure(&self.text, text::NAME).x + space::GAP {
                ctx.canvas.rounded_rect(keys, corner::FIELD, t.field());
                parts::word_in_middle(ctx.canvas, ctx.font, keys, &self.keys, text::SMALL, t.quiet());
                room.width = keys.x - space::GAP - room.x;
            }
        }
        parts::word(ctx.canvas, ctx.font, room, &self.text, text::NAME, t.quiet());
    }

    fn paint_word(&self, ctx: &mut Paint<'_>, state: State) {
        let (t, area) = (ctx.theme, ctx.bounds);
        let ink = if self.is_chosen || state != State::Rest { t.ink() } else { t.quiet() };
        let room = Rect::new(area.x + space::GAP, area.y, (area.width - space::GAP * 2.0).max(0.0), area.height);
        let end = parts::word(ctx.canvas, ctx.font, room, &self.text, text::NAME, ink) + space::NEAR;
        let room = Rect::new(end, area.y, (area.right() - end).max(0.0), area.height);
        parts::word(ctx.canvas, ctx.font, room, &self.says, text::SIDE, t.of_tone(self.tone));
    }
}

fn keys_width(font: &Font, keys: &str) -> f32 {
    font.measure(keys, text::SMALL).x + space::NEAR * 2.0
}

/// Shows that `button` is the chosen one, or that it isn't. A window whose widgets nobody touches isn't drawn again, so it is
/// looked at first.
pub fn choose(ui: &mut Ui, button: WidgetId, is_chosen: bool) {
    if ui.get::<Button>(button).is_some_and(|button| button.is_chosen != is_chosen)
        && let Some(button) = ui.get_mut::<Button>(button)
    {
        button.is_chosen = is_chosen;
    }
}

/// Puts what holds behind the word or on the icon of `button`. `true` when it says something else than before.
pub fn say(ui: &mut Ui, button: WidgetId, says: &str, tone: Tone) -> bool {
    let is_new = ui.get::<Button>(button).is_some_and(|button| button.says != says || button.tone != tone);
    if is_new && let Some(button) = ui.get_mut::<Button>(button) {
        says.clone_into(&mut button.says);
        button.tone = tone;
    }
    is_new
}

impl Widget for Button {
    fn measure(&self, font: &Font, _available: Vec2) -> Vec2 {
        let high = if self.shape == Shape::Rail { height::RAIL } else { height::BUTTON };
        Vec2::new(self.width(font), high)
    }

    fn cursor(&self, _bounds: Rect, _point: Vec2) -> Option<Cursor> {
        Some(Cursor::Pointer)
    }

    fn focusable(&self) -> bool {
        self.takes_keyboard
    }

    fn paint(&self, ctx: &mut Paint<'_>) {
        let state = self.state(ctx);
        match self.shape {
            Shape::Usual => parts::button(ctx.canvas, ctx.font, ctx.theme, ctx.bounds, self.face(), self.weight(), state),
            Shape::Rail => self.paint_rail(ctx, state),
            Shape::Field => self.paint_field(ctx, state),
            Shape::Word => self.paint_word(ctx, state),
        }
        if ctx.focus_visible() && state != State::Off {
            parts::ring(ctx.canvas, ctx.theme, ctx.bounds.expand(-line::MARK * 2.0), corner::FIELD);
        }
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) {
        if !ctx.enabled {
            return;
        }
        match &event.event {
            InputEvent::Pointer(pointer) => {
                let is_over = ctx.bounds.contains(pointer.position);
                match pointer.phase {
                    Phase::Down if pointer.button == MouseButton::Left && is_over => {
                        self.is_down = true;
                        if self.takes_keyboard {
                            ctx.focus();
                        }
                        ctx.capture();
                        ctx.consume();
                        ctx.redraw();
                    }
                    // Pulled off it a press does nothing, and pulled back it counts again.
                    Phase::Move if ctx.pressed && self.is_down != is_over => {
                        self.is_down = is_over;
                        ctx.redraw();
                    }
                    Phase::Up if pointer.button == MouseButton::Left && ctx.pressed => {
                        ctx.release();
                        ctx.redraw();
                        if std::mem::take(&mut self.is_down) && is_over {
                            ctx.emit(Action::Pressed);
                            ctx.consume();
                        }
                    }
                    Phase::Cancel if ctx.pressed => {
                        self.is_down = false;
                        ctx.release();
                        ctx.redraw();
                    }
                    _ => {}
                }
            }
            InputEvent::Key { key: Key::Enter | Key::Space, down: true, .. } if ctx.focused => {
                ctx.emit(Action::Pressed);
                ctx.consume();
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use horizon_graphics::Canvas;
    use horizon_input::InputState;

    use super::*;

    const WINDOW: Rect = Rect::new(0.0, 0.0, 400.0, 100.0);

    struct Shown {
        ui: Ui,
        id: WidgetId,
        input: InputState,
    }

    impl Shown {
        fn new(button: Button) -> Self {
            let mut ui = Ui::new();
            let size = button.measure(&ui.font, Vec2::ZERO);
            let id = ui.add(button);
            ui.style_mut(id).unwrap().size = size;
            let mut shown = Self { ui, id, input: InputState::default() };
            shown.send(InputEvent::moved(WINDOW.max()));
            shown
        }

        fn send(&mut self, event: InputEvent) {
            self.input.push(event);
            self.ui.update(&self.input, WINDOW, 0.1);
            self.input.end_frame();
            self.ui.draw(&mut Canvas::new(), 1.0);
        }

        fn hold(&mut self, down: bool, at: Vec2) {
            self.send(InputEvent::mouse(MouseButton::Left, down, at));
        }

        fn presses(&mut self) -> usize {
            self.ui.drain_actions().filter(|(_, action)| *action == Action::Pressed).count()
        }
    }

    #[test]
    fn a_press_that_is_let_go_beside_it_does_nothing() {
        let mut shown = Shown::new(Button::new("Run").with_icon(Icon::Play));
        let on = shown.ui.bounds(shown.id).unwrap().center();
        let beside = Vec2::new(390.0, 90.0);
        shown.hold(true, on);
        shown.send(InputEvent::moved(beside));
        shown.hold(false, beside);
        assert_eq!(shown.presses(), 0);
        shown.hold(true, on);
        shown.hold(false, on);
        assert_eq!(shown.presses(), 1);
    }

    #[test]
    fn what_holds_behind_a_word_makes_it_wider_and_is_only_written_once() {
        let mut shown = Shown::new(Button::new("Problems").shaped(Shape::Word));
        let font = Font::ui();
        let wide = |shown: &Shown| shown.ui.get::<Button>(shown.id).unwrap().width(&font);
        let alone = wide(&shown);
        assert!(say(&mut shown.ui, shown.id, "1", Tone::Wrong));
        assert!(!say(&mut shown.ui, shown.id, "1", Tone::Wrong));
        assert!(wide(&shown) > alone);
    }
}
