//! What Hex shows while no file is open, after sheet 11 of the look: what can be done at the left, and at the right what
//! somebody worked on last, a large card for the last one and small ones for those before it.
//!
//! The screen knows nothing of the disk or of the settings. The app gives it a [`Page`] and does what was pressed.

mod draw;
pub mod looking;
pub mod notes;
mod places;
#[cfg(test)]
mod tests;

use std::path::PathBuf;
use std::sync::Arc;

use glam::Vec2;
use horizon_core::Rect;
use horizon_graphics::{Font, Image};
use horizon_input::{Event, InputEvent, Key, Modifiers, MouseButton, Phase};
use horizon_ui::look::{Family, Icon};
use horizon_ui::{Action, ContextMenuEntry, Cursor, EventCtx, Paint, Ui, Widget, WidgetId};

use crate::bridge::AppAction;
use crate::theme::Theme;
use looking::Excerpt;
use places::{Counts, Places};

/// What stands at the end of a line.
#[derive(Debug, Clone, Default, PartialEq)]
pub enum Behind {
    #[default]
    Nothing,
    Keys(String),
    Says(String),
}

/// One thing to do in the column at the left.
#[derive(Debug, Clone, PartialEq)]
pub struct Line {
    pub icon: Icon,
    pub name: String,
    pub behind: Behind,
    pub does: AppAction,
}

impl Line {
    pub fn new(icon: Icon, name: impl Into<String>, does: AppAction) -> Self {
        Self { icon, name: name.into(), behind: Behind::Nothing, does }
    }

    /// The keys that do the same, none if they are empty.
    #[must_use]
    pub fn with_keys(mut self, keys: String) -> Self {
        self.behind = if keys.is_empty() { Behind::Nothing } else { Behind::Keys(keys) };
        self
    }
}

/// How far somebody is with the first steps, and the next one.
#[derive(Debug, Clone, PartialEq)]
pub struct Steps {
    pub done: usize,
    pub of: usize,
    pub next: String,
    /// What it is good for, while the pointer is on it.
    pub tip: String,
    pub does: AppAction,
}

/// What a card shows above its words.
#[derive(Debug, Clone)]
pub enum Art {
    Sign(Icon, Family),
    Image(Image),
    Code(Arc<Excerpt>),
}

/// Something somebody worked on, or something to begin with.
#[derive(Debug, Clone)]
pub struct Card {
    pub name: String,
    /// The line below the name, with more in it on the large card.
    pub says: String,
    pub says_large: String,
    /// What the button of the large card says.
    pub button: &'static str,
    pub art: Art,
    /// Its whole path, while the pointer is on it.
    pub tip: String,
    pub does: Vec<AppAction>,
    /// What it is in the lists of recent files and folders, to be taken out there.
    pub recent: Option<PathBuf>,
}

/// All that the screen shows.
#[derive(Debug, Clone, Default)]
pub struct Page {
    pub version: String,
    pub things: Vec<Line>,
    pub steps: Option<Steps>,
    pub more: Vec<Line>,
    pub cards: Vec<Card>,
    /// How many there are in all, which opens the list of them.
    pub all: Option<Line>,
}

/// What can be pressed, in the order in which Tab goes through it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Spot {
    Thing(usize),
    Step,
    More(usize),
    Card(usize),
    All,
}

/// Something that somebody wants from the app.
#[derive(Debug, Clone, PartialEq)]
pub enum Wish {
    Do(Vec<AppAction>),
    /// The first steps aren't to be shown any more.
    HideSteps,
    /// Take it out of the lists of recent files and folders.
    Forget(PathBuf),
}

/// The entries of its menus.
const HIDE_STEPS: &str = "start.hide_steps";
const FORGET: &str = "start.forget";

pub struct StartScreen {
    page: Page,
    /// The font of the code on the cards.
    code: Font,
    /// The part that has the keyboard while the screen does.
    at: Spot,
    over: Option<Spot>,
    held: Option<Spot>,
    scroll: f32,
    wishes: Vec<Wish>,
}

impl Default for StartScreen {
    fn default() -> Self {
        Self {
            page: Page::default(),
            code: Font::mono(),
            at: Spot::Card(0),
            over: None,
            held: None,
            scroll: 0.0,
            wishes: Vec::new(),
        }
    }
}

impl StartScreen {
    pub fn show(&mut self, page: Page) {
        self.page = page;
        let is_there = self.spots().any(|spot| spot == self.at);
        if !is_there {
            self.at = self.first();
        }
    }

    #[must_use]
    pub const fn page(&self) -> &Page {
        &self.page
    }

    pub fn set_code_font(&mut self, font: Font) {
        self.code = font;
    }

    /// What was asked for since the last time.
    pub fn take_wishes(&mut self) -> Vec<Wish> {
        std::mem::take(&mut self.wishes)
    }

    fn places(&self, room: Rect) -> Places {
        let page = &self.page;
        let counts =
            Counts { things: page.things.len(), has_steps: page.steps.is_some(), more: page.more.len(), cards: page.cards.len() };
        Places::of(room, counts, self.scroll)
    }

    /// Where Enter goes on, the last project if there is one.
    fn first(&self) -> Spot {
        if self.page.cards.is_empty() { Spot::Thing(0) } else { Spot::Card(0) }
    }

    fn spots(&self) -> impl Iterator<Item = Spot> {
        let page = &self.page;
        let things = (0..page.things.len()).map(Spot::Thing);
        let more = (0..page.more.len()).map(Spot::More);
        let cards = (0..page.cards.len()).map(Spot::Card);
        let step = page.steps.as_ref().map(|_| Spot::Step);
        let all = page.all.as_ref().filter(|_| !page.cards.is_empty()).map(|_| Spot::All);
        things.chain(step).chain(more).chain(cards).chain(all)
    }

    /// Those there is room for, with where they are.
    fn shown(&self, places: &Places) -> Vec<(Spot, Rect)> {
        let area = |spot: Spot| match spot {
            Spot::Thing(at) => places.things.get(at).copied(),
            Spot::Step => places.steps.map(|steps| steps.next),
            Spot::More(at) => places.more.get(at).copied(),
            Spot::Card(at) => places.cards.get(at).copied(),
            Spot::All => Some(places.foot),
        };
        self.spots().filter_map(|spot| Some((spot, area(spot)?))).collect()
    }

    fn spot_at(&self, room: Rect, point: Vec2) -> Option<Spot> {
        if !room.contains(point) {
            return None;
        }
        let places = self.places(room);
        self.shown(&places).into_iter().find(|(_, area)| area.contains(point)).map(|(spot, _)| spot)
    }

    fn press(&mut self, spot: Spot, ctx: &mut EventCtx) {
        let page = &self.page;
        let does = match spot {
            Spot::Thing(at) => page.things.get(at).map(|line| vec![line.does.clone()]),
            Spot::Step => page.steps.as_ref().map(|steps| vec![steps.does.clone()]),
            Spot::More(at) => page.more.get(at).map(|line| vec![line.does.clone()]),
            Spot::Card(at) => page.cards.get(at).map(|card| card.does.clone()),
            Spot::All => page.all.as_ref().map(|line| vec![line.does.clone()]),
        };
        if let Some(does) = does {
            self.wishes.push(Wish::Do(does));
            ctx.emit(Action::Pressed);
        }
    }

    /// Goes to a part with the keyboard and scrolls no further than it has to, so that all of it can be seen.
    fn go_to(&mut self, spot: Spot, ctx: &mut EventCtx) {
        self.at = spot;
        let places = self.places(ctx.bounds);
        if let Some((_, area)) = self.shown(&places).into_iter().find(|(there, _)| *there == spot) {
            let above = (ctx.bounds.y - area.y).max(0.0);
            let below = (area.bottom() - ctx.bounds.bottom()).max(0.0);
            self.scroll = (self.scroll.clamp(0.0, places.overflow) + below - above).clamp(0.0, places.overflow);
        }
        ctx.redraw();
    }

    /// The part that is next in a direction, seen from the one with the keyboard. What stands more to the side is further away.
    fn beside(&self, room: Rect, key: Key) -> Option<Spot> {
        let places = self.places(room);
        let shown = self.shown(&places);
        let from = shown.iter().find(|(spot, _)| *spot == self.at)?.1;
        let way = match key {
            Key::Up => Vec2::NEG_Y,
            Key::Down => Vec2::Y,
            Key::Left => Vec2::NEG_X,
            Key::Right => Vec2::X,
            _ => return None,
        };
        // The room between two sides that face each other, and how far apart the two are across the direction.
        let far = |to: Rect| {
            let apart = |low: f32, high: f32| low.max(high).max(0.0);
            let across_x = apart(to.x - from.right(), from.x - to.right());
            let across_y = apart(to.y - from.bottom(), from.y - to.bottom());
            let (along, across) = if way.x == 0.0 { (across_y, across_x) } else { (across_x, across_y) };
            let is_ahead = (to.center() - from.center()).dot(way) > 0.0 && along > 0.0 || along == 0.0 && across == 0.0;
            is_ahead.then_some(along + across * 4.0)
        };
        let others = shown.iter().filter(|(spot, _)| *spot != self.at);
        let ahead = others.filter_map(|(spot, area)| Some((*spot, far(*area)?)));
        ahead.min_by(|a, b| a.1.total_cmp(&b.1)).map(|(spot, _)| spot)
    }

    fn key(&mut self, ctx: &mut EventCtx, key: Key, modifiers: Modifiers) -> bool {
        if modifiers.primary() || modifiers.alt {
            return false;
        }
        match key {
            Key::Tab => {
                let places = self.places(ctx.bounds);
                let shown = self.shown(&places);
                let at = shown.iter().position(|(spot, _)| *spot == self.at).unwrap_or(0);
                let next = if modifiers.shift { at.checked_sub(1) } else { Some(at + 1) };
                // Behind the last one comes the next part of the window.
                let Some(&(next, _)) = next.and_then(|next| shown.get(next)) else {
                    return false;
                };
                self.go_to(next, ctx);
            }
            Key::Enter | Key::KeypadEnter | Key::Space => self.press(self.at, ctx),
            Key::Home => self.go_to(Spot::Thing(0), ctx),
            Key::Up | Key::Down | Key::Left | Key::Right => {
                if let Some(next) = self.beside(ctx.bounds, key) {
                    self.go_to(next, ctx);
                }
            }
            Key::Delete => match self.at {
                Spot::Card(at) => return self.forget(at, ctx),
                _ => return false,
            },
            _ => return false,
        }
        true
    }

    fn forget(&mut self, card: usize, ctx: &mut EventCtx) -> bool {
        let Some(path) = self.page.cards.get(card).and_then(|card| card.recent.clone()) else {
            return false;
        };
        self.wishes.push(Wish::Forget(path));
        ctx.emit(Action::Pressed);
        true
    }

    fn scroll_by(&mut self, room: Rect, by: f32) -> bool {
        let most = self.places(room).overflow;
        let to = (self.scroll.clamp(0.0, most) + by).clamp(0.0, most);
        let is_new = to != self.scroll;
        self.scroll = to;
        is_new
    }
}

impl Widget for StartScreen {
    fn focusable(&self) -> bool {
        true
    }

    fn wants_tab(&self) -> bool {
        true
    }

    fn focus_entered(&mut self, reverse: bool) {
        let entered = if reverse { self.spots().last() } else { self.spots().next() };
        self.at = entered.unwrap_or(self.at);
    }

    fn accepts_scroll(&self) -> bool {
        true
    }

    fn measure(&self, _font: &Font, available: Vec2) -> Vec2 {
        available
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) {
        match &event.event {
            InputEvent::Pointer(pointer) => {
                let over = self.spot_at(ctx.bounds, pointer.position);
                match pointer.phase {
                    Phase::Down if pointer.button == MouseButton::Left => {
                        self.held = over;
                        // A press beside everything leaves Enter where it was.
                        self.at = over.unwrap_or(self.at);
                        ctx.focus();
                        if over.is_some() {
                            ctx.capture();
                        }
                        ctx.consume();
                    }
                    Phase::Up if self.held.is_some() => {
                        let held = self.held.take();
                        ctx.release();
                        ctx.consume();
                        if held == over
                            && let Some(spot) = held
                        {
                            self.press(spot, ctx);
                        }
                    }
                    Phase::Cancel => self.held = None,
                    _ => {}
                }
                if over != self.over || pointer.phase != Phase::Move {
                    self.over = over;
                    ctx.redraw();
                }
            }
            InputEvent::MouseMotion(point) => {
                let over = self.spot_at(ctx.bounds, *point);
                if over != self.over {
                    self.over = over;
                    ctx.redraw();
                }
            }
            InputEvent::Scroll(scroll) if ctx.bounds.contains(event.mouse) => {
                if self.scroll_by(ctx.bounds, -scroll.pixels(ctx.bounds.size()).y) {
                    self.over = self.spot_at(ctx.bounds, event.mouse);
                    ctx.redraw();
                    ctx.consume();
                }
            }
            InputEvent::Key { key, down: true, .. } if ctx.focused && self.key(ctx, *key, event.modifiers) => {
                ctx.consume();
                ctx.redraw();
            }
            InputEvent::Focus(_) => ctx.redraw(),
            _ => {}
        }
    }

    fn tick(&mut self, ctx: &mut EventCtx, _dt: f32) {
        if !ctx.hovered && self.held.is_none() && self.over.take().is_some() {
            ctx.redraw();
        }
    }

    fn cursor(&self, bounds: Rect, point: Vec2) -> Option<Cursor> {
        self.spot_at(bounds, point).map(|_| Cursor::Pointer)
    }

    fn tooltip_at(&self, bounds: Rect, point: Vec2) -> Option<String> {
        let said = match self.spot_at(bounds, point)? {
            Spot::Card(at) => &self.page.cards.get(at)?.tip,
            Spot::Step => &self.page.steps.as_ref()?.tip,
            _ => return None,
        };
        (!said.is_empty()).then(|| said.clone())
    }

    fn context_menu_at(&self, bounds: Rect, point: Vec2) -> Vec<ContextMenuEntry> {
        match self.spot_at(bounds, point) {
            Some(Spot::Card(at)) if self.page.cards.get(at).is_some_and(|card| card.recent.is_some()) => {
                vec![ContextMenuEntry::new(&format!("{FORGET}.{at}"), "Remove from Recent")]
            }
            Some(Spot::Step) => vec![ContextMenuEntry::new(HIDE_STEPS, "Hide First Steps")],
            _ => Vec::new(),
        }
    }

    fn on_context_menu_action(&mut self, id: &str, ctx: &mut EventCtx) -> bool {
        if id == HIDE_STEPS {
            self.wishes.push(Wish::HideSteps);
            ctx.emit(Action::Pressed);
            return true;
        }
        let card = id.strip_prefix(FORGET).and_then(|rest| rest.strip_prefix('.')?.parse().ok());
        card.is_some_and(|card| self.forget(card, ctx))
    }

    fn paint(&self, ctx: &mut Paint<'_>) {
        self.draw(ctx);
    }
}

/// The start screen as a part of the window.
#[derive(Debug, Default)]
pub struct WelcomeView {
    root: Option<WidgetId>,
}

impl WelcomeView {
    /// Puts it into `ui`, once.
    pub fn mount(&mut self, ui: &mut Ui, parent: Option<WidgetId>, _theme: &Theme) -> WidgetId {
        *self.root.get_or_insert_with(|| match parent {
            Some(parent) => ui.add_child(parent, StartScreen::default()),
            None => ui.add(StartScreen::default()),
        })
    }

    #[must_use]
    pub const fn root(&self) -> Option<WidgetId> {
        self.root
    }

    pub fn set_visible(&self, ui: &mut Ui, visible: bool) {
        if let Some(root) = self.root {
            ui.set_visible(root, visible);
        }
    }
}
