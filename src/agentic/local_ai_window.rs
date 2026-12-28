//! The page of the model on this computer: which program and which model it is, how much it may take, and what the server said
//! when it was started. It asks for changes, the rest is done in `app/agentic/local_page.rs`.

use std::cell::RefCell;

use glam::Vec2;
use horizon_core::Rect;
use horizon_graphics::Font;
use horizon_input::{Event, InputEvent, MouseButton, Phase};
use horizon_ui::look::{State, control, corner, height, icon, parts, space, text};
use horizon_ui::theme::Elevation;
use horizon_ui::{Cursor, EventCtx, Paint, Theme, Widget};

/// The least and the most tokens that can be chosen. Each step of the slider doubles them.
const CONTEXT: [u32; 2] = [2048, 262_144];
/// Where the parts of a model can be, in the words of the settings and as the page calls them.
pub const PLACES: [(&str, &str); 4] = [("auto", "What fits"), ("gpu", "GPU"), ("hybrid", "Both"), ("cpu", "CPU")];
/// The name of a setting stands in this much of a line.
const NAMES: f32 = 130.0;
/// The numbers behind the slider.
const NUMBER: f32 = 110.0;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum LocalState {
    #[default]
    Off,
    Starts,
    /// `ours` when this Hex has started it, so it can end it too.
    Runs { ours: bool },
    /// It can't be started, and why.
    Broken(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LocalAiEvent {
    ChooseProgram,
    ChooseModel,
    Start,
    Stop,
    Context(u32),
    /// One of [`PLACES`].
    Place(usize),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LocalAiSnapshot {
    pub state: LocalState,
    /// Empty when it is looked for on the PATH.
    pub program: String,
    pub model: String,
    pub port: u16,
    pub context: u32,
    pub place: usize,
    pub log: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Hit {
    Switch,
    Program,
    Model,
    Context,
    Place,
}

#[derive(Default)]
pub struct LocalAiWindow {
    snap: LocalAiSnapshot,
    events: Vec<LocalAiEvent>,
    hover: Option<Hit>,
    pressed: Option<Hit>,
    pointer: Option<Vec2>,
    /// The places of the last paint.
    places: RefCell<Vec<(Rect, Hit)>>,
}

impl LocalAiWindow {
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether it is something new.
    pub fn set_snapshot(&mut self, snap: LocalAiSnapshot) -> bool {
        let is_new = self.snap != snap;
        self.snap = snap;
        is_new
    }

    pub fn take_events(&mut self) -> Vec<LocalAiEvent> {
        std::mem::take(&mut self.events)
    }

    fn at(&self, point: Vec2) -> Option<(Rect, Hit)> {
        self.places.borrow().iter().find(|(place, _)| place.contains(point)).copied()
    }

    fn state(&self, hit: Hit) -> State {
        match (self.hover == Some(hit), self.pressed == Some(hit)) {
            (true, true) => State::Pressed,
            (true, false) => State::Over,
            _ => State::Rest,
        }
    }

    /// What it does, in a sentence, and what the button beside it says if there is something to do.
    fn says(&self) -> (String, Option<&'static str>) {
        let port = self.snap.port;
        match &self.snap.state {
            LocalState::Off => ("It isn't running. It starts by itself when a chat or AI Edit asks it something.".to_owned(), Some("Start")),
            LocalState::Starts => ("It loads the model. That takes a while.".to_owned(), Some("Stop")),
            LocalState::Runs { ours: true } => (format!("It runs, on port {port}. Changes below count when it is started again."), Some("Stop")),
            LocalState::Runs { ours: false } => (format!("Another program has started it on port {port}, so Hex uses it as it is."), None),
            LocalState::Broken(why) => (why.clone(), None),
        }
    }

    fn drag(&mut self, place: Rect, x: f32) {
        let [least, most] = CONTEXT;
        let steps = parts::share_at(place, x) * (most / least).ilog2() as f32;
        let tokens = least << steps.round() as u32;
        if tokens != self.snap.context {
            self.snap.context = tokens;
            self.events.push(LocalAiEvent::Context(tokens));
        }
    }

    fn press(&mut self, hit: Hit, place: Rect, point: Vec2) {
        self.events.push(match hit {
            Hit::Switch if matches!(self.snap.state, LocalState::Off) => LocalAiEvent::Start,
            Hit::Switch => LocalAiEvent::Stop,
            Hit::Program => LocalAiEvent::ChooseProgram,
            Hit::Model => LocalAiEvent::ChooseModel,
            Hit::Place => {
                let at = ((point.x - place.x) / place.width.max(1.0) * PLACES.len() as f32) as usize;
                LocalAiEvent::Place(at.min(PLACES.len() - 1))
            }
            Hit::Context => return,
        });
    }

    /// The name of a setting, and the room for it behind that.
    fn setting(ctx: &mut Paint<'_>, t: &Theme, row: Rect, name: &str) -> Rect {
        parts::word(ctx.canvas, ctx.font, Rect::new(row.x, row.y, NAMES, row.height), name, text::NAME, t.quiet());
        Rect::new(row.x + NAMES, row.y, (row.width - NAMES).max(0.0), row.height)
    }
}

impl Widget for LocalAiWindow {
    fn focusable(&self) -> bool {
        true
    }

    fn measure(&self, _font: &Font, available: Vec2) -> Vec2 {
        available
    }

    fn cursor(&self, _bounds: Rect, point: Vec2) -> Option<Cursor> {
        self.at(point).map(|_| Cursor::Pointer)
    }

    fn paint(&self, ctx: &mut Paint<'_>) {
        let (t, font) = (*ctx.theme, ctx.font.clone());
        let page = Rect::new(ctx.bounds.x + space::APART, ctx.bounds.y + space::STEP, (ctx.bounds.width - space::APART * 2.0).max(0.0), (ctx.bounds.height - space::STEP - space::APART).max(0.0));
        let mut places = Vec::new();

        let (says, does) = self.says();
        let mut head = Rect::new(page.x, page.y, page.width, height::HEAD);
        if let Some(does) = does {
            let (face, variant) = (parts::Face::text(does), if does == "Start" { parts::Variant::Primary } else { parts::Variant::Secondary });
            let place = parts::at_end(&mut head, parts::button_width(&font, face, variant));
            parts::button(ctx.canvas, &font, &t, place, face, variant, self.state(Hit::Switch));
            places.push((place, Hit::Switch));
        }
        let (dot, ink) = match self.snap.state {
            LocalState::Runs { .. } => (t.success, t.ink()),
            LocalState::Starts => (t.info(), t.ink()),
            LocalState::Off => (t.quiet(), t.ink()),
            LocalState::Broken(_) => (t.danger, t.wrong()),
        };
        ctx.canvas.circle(Vec2::new(head.x + control::KNOB, head.center().y), control::POINT, dot);
        let words = Rect::new(head.x + icon::USUAL + space::GAP, head.y, (head.width - icon::USUAL - space::GAP).max(0.0), head.height);
        parts::word(ctx.canvas, &font, words, &says, text::NAME, ink);

        let mut row = Rect::new(page.x, head.bottom() + space::GAP, page.width, height::HEAD);
        parts::rule(ctx.canvas, &t, page.x, row.y - space::TIGHT, page.width);
        let program = if self.snap.program.is_empty() { "llama-server, wherever the PATH has it" } else { &self.snap.program };
        let model = if self.snap.model.is_empty() { "None is chosen, it is a file that ends in .gguf" } else { &self.snap.model };
        for (name, value, hit) in [("Program", program, Hit::Program), ("Model", model, Hit::Model)] {
            let mut room = Self::setting(ctx, &t, row, name);
            let face = parts::Face::text("Choose\u{2026}");
            let place = parts::at_end(&mut room, parts::button_width(&font, face, parts::Variant::Secondary));
            parts::button(ctx.canvas, &font, &t, place, face, parts::Variant::Secondary, self.state(hit));
            places.push((place, hit));
            parts::word(ctx.canvas, &font, room, value, text::NAME, t.ink());
            row.y += row.height;
        }

        let room = Self::setting(ctx, &t, row, "Context");
        let track = Rect::new(room.x, room.y, (room.width - NUMBER).max(0.0), room.height);
        let [least, most] = CONTEXT;
        let share = (self.snap.context.max(least) as f32 / least as f32).log2() / (most / least).ilog2() as f32;
        parts::slider(ctx.canvas, &t, track, Some(share), self.state(Hit::Context));
        parts::word_at_end(ctx.canvas, &font, room, &format!("{} tokens", self.snap.context), text::NAME, t.ink());
        places.push((track, Hit::Context));
        row.y += row.height;

        let room = Self::setting(ctx, &t, row, "Runs on the");
        let choice = Rect::new(room.x, room.center().y - height::BUTTON * 0.5, height::FOOT * 4.0, height::BUTTON);
        parts::segments(ctx.canvas, &font, &t, choice, &PLACES.map(|(_, name)| name), Some(self.snap.place), self.pointer);
        places.push((choice, Hit::Place));
        row.y += row.height + space::GAP;

        let log = Rect::new(page.x, row.y, page.width, (page.bottom() - row.y).max(0.0));
        parts::lifted(ctx.canvas, &t, log, t.radius(corner::BUTTON), t.field(), Elevation::Flat);
        let lines = ((log.height - space::GAP * 2.0) / height::BADGE).max(0.0) as usize;
        let mut at = Rect::new(log.x + space::EDGE, log.y + space::GAP, (log.width - space::EDGE * 2.0).max(0.0), height::BADGE);
        if self.snap.log.is_empty() {
            parts::word(ctx.canvas, &font, at, "What happens to the server stands here.", text::SIDE, t.quiet());
        }
        for said in &self.snap.log[self.snap.log.len().saturating_sub(lines)..] {
            parts::word(ctx.canvas, &font, at, said, text::SIDE, t.ink());
            at.y += at.height;
        }
        *self.places.borrow_mut() = places;
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) {
        match &event.event {
            InputEvent::Pointer(pointer) if pointer.phase == Phase::Move => {
                self.pointer = Some(pointer.position);
                self.hover = self.at(pointer.position).map(|(_, hit)| hit);
                if self.pressed == Some(Hit::Context) {
                    let track = self.places.borrow().iter().find(|(_, hit)| *hit == Hit::Context).map(|(place, _)| *place);
                    if let Some(track) = track {
                        self.drag(track, pointer.position.x);
                    }
                }
                ctx.redraw();
            }
            InputEvent::Pointer(pointer) if pointer.phase == Phase::Down && pointer.button == MouseButton::Left && ctx.bounds.contains(pointer.position) => {
                ctx.focus();
                ctx.consume();
                if let Some((place, hit)) = self.at(pointer.position) {
                    self.pressed = Some(hit);
                    ctx.capture();
                    if hit == Hit::Context {
                        self.drag(place, pointer.position.x);
                    }
                }
                ctx.redraw();
            }
            InputEvent::Pointer(pointer) if matches!(pointer.phase, Phase::Up | Phase::Cancel) => {
                let Some(pressed) = self.pressed.take() else { return };
                ctx.release();
                ctx.consume();
                if pointer.phase == Phase::Up
                    && let Some((place, hit)) = self.at(pointer.position)
                    && hit == pressed
                {
                    self.press(hit, place, pointer.position);
                }
                ctx.redraw();
            }
            InputEvent::Scroll(_) if ctx.bounds.contains(event.mouse) => ctx.consume(),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window(state: LocalState) -> LocalAiWindow {
        let mut window = LocalAiWindow::new();
        window.set_snapshot(LocalAiSnapshot { state, context: 8192, port: 8080, ..LocalAiSnapshot::default() });
        window
    }

    #[test]
    fn the_button_does_what_it_says() {
        let does = |state: LocalState| {
            let mut window = window(state);
            let says = window.says().1;
            window.press(Hit::Switch, Rect::ZERO, Vec2::ZERO);
            says.map(|says| (says, window.take_events().remove(0)))
        };
        assert_eq!(does(LocalState::Off), Some(("Start", LocalAiEvent::Start)));
        assert_eq!(does(LocalState::Starts), Some(("Stop", LocalAiEvent::Stop)));
        assert_eq!(does(LocalState::Runs { ours: true }), Some(("Stop", LocalAiEvent::Stop)));
        // What Hex didn't start it doesn't end.
        assert_eq!(does(LocalState::Runs { ours: false }), None);
        assert_eq!(does(LocalState::Broken("No model".into())), None);
    }

    #[test]
    fn the_slider_doubles_the_context() {
        let mut window = window(LocalState::Off);
        let track = Rect::new(0.0, 0.0, 400.0, 30.0);
        window.drag(track, -50.0);
        window.drag(track, 1000.0);
        window.drag(track, 230.0);
        let set: Vec<u32> = window.take_events().into_iter().filter_map(|event| if let LocalAiEvent::Context(tokens) = event { Some(tokens) } else { None }).collect();
        assert_eq!(set[..2], [CONTEXT[0], CONTEXT[1]]);
        assert_eq!(set[2], 32_768);
    }

    #[test]
    fn a_place_is_the_part_that_was_pressed() {
        let mut window = window(LocalState::Off);
        for (x, at) in [(1.0, 0), (80.0, 1), (160.0, 2), (299.0, 3), (300.0, 3)] {
            window.press(Hit::Place, Rect::new(0.0, 0.0, 300.0, 30.0), Vec2::new(x, 5.0));
            assert_eq!(window.take_events(), [LocalAiEvent::Place(at)]);
        }
    }
}
