//! The panel Time Travel below the code, after sheet 7 of the look: where a program is in its history, what happened there, and
//! the values somebody pinned, all over the same time. The hand of the graph goes to a moment, in a session of the debugger
//! that keeps its history and in a running game.

use std::sync::LazyLock;

use glam::Vec2;
use horizon_core::Rect;
use horizon_graphics::Font;
use horizon_input::{Event, InputEvent, MouseButton, Phase};
use horizon_syntax::SyntaxKind;
use horizon_ui::look::parts::{self, Face, Variant};
use horizon_ui::look::{Family, Icon, Ink, State, height, line, space, text};
use horizon_ui::theme::Tone;
use horizon_ui::time_graph::{TimeGraph, TimeLine, TimeMark};
use horizon_ui::{Action, Cursor, EventCtx, Paint, Widget};

use super::debug_panel::{DebugViewAction, apply_debug_actions};
use super::ribbon::MarkKind;
use super::timeline::MarkerKind;
use crate::bridge::AppAction;
use crate::tools::Tools;
use crate::words::counted;

static WORDS: LazyLock<Font> = LazyLock::new(Font::ui);

/// A game has this many ticks in a second.
const TICKS: f64 = 60.0;
/// The colors of the pinned values, which begin again after the last.
const INKS: [SyntaxKind; 5] =
    [SyntaxKind::Property, SyntaxKind::Number, SyntaxKind::Type, SyntaxKind::Text, SyntaxKind::Keyword];

/// What the moments of the history that is shown are.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Of {
    /// The ticks of a running game.
    Game,
    /// The ticks that the debugger keeps.
    #[default]
    Ticks,
    /// The steps of a script that runs by itself.
    Steps,
}

impl Of {
    const fn unit(self) -> &'static str {
        match self {
            Self::Game | Self::Ticks => "tick",
            Self::Steps => "step",
        }
    }
}

/// Where the program is in its history.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Place {
    of: Of,
    oldest: u64,
    newest: u64,
    at: u64,
    can_go: bool,
}

/// What is at the right end of the head.
struct Right {
    parts: Vec<(Part, Rect)>,
    /// Where the words for what happened end.
    counts: f32,
    /// Where the room for the words at the left ends.
    free: f32,
}

/// What the panel shows of the debugger.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Seen {
    place: Place,
    /// There is a history to show.
    is_there: bool,
    /// It stands at an error.
    is_wrong: bool,
    /// Of the marks, the pinned values and the session.
    revisions: [u64; 3],
}

impl Seen {
    fn of(tools: &Tools, game: Option<(u64, u64, u64)>) -> Self {
        let debug = &tools.debug;
        // While a script of a game runs under the debugger there is nothing to go back to.
        let is_free = !debug.is_debugging() || debug.is_held_game();
        let game = game.filter(|_| !debug.is_debugging() || debug.is_game());
        Self {
            place: place_of(tools, game),
            is_there: (game.is_some() && is_free) || (debug.is_hidl() && debug.is_stopped()),
            is_wrong: debug.is_trapped(),
            revisions: [debug.ribbon().revision(), debug.pins().revision(), debug.view_revision()],
        }
    }
}

/// A part of the head that can be pressed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Part {
    /// A pinned value, which goes with a press.
    Pin(usize),
    Before,
    After,
    Close,
}

/// A pinned value as the head shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Pinned {
    name: String,
    /// What it is now, for one that is no number and has no line.
    says: String,
    ink: Ink,
}

pub struct TimeTravel {
    place: Place,
    seen: Option<Seen>,
    /// The history of the running game, its oldest, newest and present tick.
    game: Option<(u64, u64, u64)>,
    graph: TimeGraph,
    pins: Vec<Pinned>,
    /// How often it stopped, how often the script changed.
    counts: [usize; 2],
    pointer: Option<Vec2>,
    /// What somebody asked for and nobody did yet.
    goes_to: Option<u64>,
    unpins: Vec<String>,
    is_closed: bool,
}

impl Default for TimeTravel {
    fn default() -> Self {
        Self::new()
    }
}

impl TimeTravel {
    pub fn new() -> Self {
        Self {
            place: Place::default(),
            seen: None,
            game: None,
            graph: TimeGraph::new("tick", 0.0),
            pins: Vec::new(),
            counts: [0; 2],
            pointer: None,
            goes_to: None,
            unpins: Vec::new(),
            is_closed: false,
        }
    }

    /// Says where a running game is in its history, as its oldest, newest and present tick. The debugger of a game knows
    /// nothing of its ticks, so these stay while it holds a script of the game.
    pub fn show_game(&mut self, game: Option<(u64, u64, u64)>) {
        self.game = game;
    }

    /// Whether there is a history to show: that of a game, or of a session with HIDL that stands still.
    pub fn is_there(&self) -> bool {
        self.seen.is_some_and(|seen| seen.is_there)
    }

    /// Whether the hand is dragged.
    pub const fn is_held(&self) -> bool {
        self.graph.is_held()
    }

    /// How high the panel is.
    pub fn whole(&self) -> f32 {
        height::STRIP + self.graph.whole() + space::INNER
    }

    pub fn has_actions(&self) -> bool {
        self.goes_to.is_some() || !self.unpins.is_empty() || self.is_closed
    }

    /// Whether the cross was pressed since the last call.
    pub fn take_closed(&mut self) -> bool {
        std::mem::take(&mut self.is_closed)
    }

    /// Does what was asked for, and answers with what the app has to do.
    pub fn apply_to_tools(&mut self, tools: &mut Tools) -> Vec<AppAction> {
        for name in std::mem::take(&mut self.unpins) {
            tools.debug.unpin_value(&name);
        }
        let mut out = Vec::new();
        let Some(moment) = self.goes_to.take() else {
            return out;
        };
        if self.place.of == Of::Steps {
            tools.debug.jump_to_step(moment);
            return out;
        }
        tools.debug.ribbon_mut().aim_engine(moment);
        match (self.place.of, &mut self.game) {
            // The game answers a few frames later.
            (Of::Game, Some((_, _, at))) => *at = moment,
            (Of::Game, None) => {}
            _ => apply_debug_actions(tools, vec![DebugViewAction::JumpToTick(moment)], &mut out),
        }
        out
    }

    /// Whether the debugger or the game has something that isn't shown yet.
    pub fn is_behind(&self, tools: &Tools) -> bool {
        self.seen != Some(Seen::of(tools, self.game))
    }

    /// Copies what the debugger knows.
    pub fn sync_from_tools(&mut self, tools: &Tools) {
        let (debug, seen) = (&tools.debug, Seen::of(tools, self.game));
        let place = seen.place;
        self.place = place;
        self.seen = Some(seen);
        self.graph.set_unit(place.of.unit(), if place.of == Of::Game { TICKS } else { 0.0 });
        self.graph.set_time(place.oldest as f64, place.newest as f64, place.at as f64);
        self.graph.set_stops(if place.of == Of::Ticks { kept(tools, place) } else { Vec::new() });
        self.graph.set_marks(marks(tools, place.of));
        let is_kind = |wanted: MarkKind| debug.ribbon().marks().filter(|mark| mark.kind == wanted).count();
        self.counts = [is_kind(MarkKind::Breakpoint), is_kind(MarkKind::Reload)];
        self.take_pins(tools);
    }

    fn take_pins(&mut self, tools: &Tools) {
        let pins = tools.debug.pins();
        self.pins.clear();
        let mut lines = Vec::new();
        for (row, ink) in pins.rows().iter().zip(INKS.iter().cycle()) {
            let ink = Ink::Code(*ink);
            let is_number = pins.range(row).is_some();
            self.pins.push(Pinned {
                name: row.name().to_owned(),
                says: if is_number { String::new() } else { row.text().to_owned() },
                ink,
            });
            if is_number {
                let sample = |index| Some((pins.position(index)? as f64, pins.sample(row, index).unwrap_or(f32::NAN)));
                let points = (0..pins.len()).filter_map(sample).collect();
                lines.push(TimeLine { name: row.name().to_owned(), ink, points });
            }
        }
        self.graph.set_lines(lines);
    }

    /// Where the hand is, which is ahead of the program while it is dragged.
    fn at(&self) -> u64 {
        self.graph.at() as u64
    }

    /// Whether an earlier moment is looked at.
    fn is_back(&self) -> bool {
        self.at() < self.place.newest
    }

    fn go(&mut self, moment: f64) {
        if self.place.can_go {
            self.goes_to = Some(moment as u64);
        }
    }

    fn head(bounds: Rect) -> Rect {
        Rect::new(bounds.x + space::EDGE, bounds.y, (bounds.width - space::EDGE * 2.0).max(0.0), height::STRIP)
    }

    fn plot(&self, bounds: Rect) -> Rect {
        let head = Self::head(bounds);
        Rect::new(head.x, head.bottom(), head.width, self.graph.whole().min((bounds.bottom() - head.bottom()).max(0.0)))
    }

    fn right(&self, bounds: Rect) -> Right {
        let mut head = Self::head(bounds);
        head.width += space::NEAR;
        let mut parts = Vec::new();
        for part in [Part::Close, Part::After, Part::Before] {
            head.width -= height::BUTTON;
            parts.push((part, Rect::new(head.right(), head.center().y - height::BUTTON * 0.5, height::BUTTON, height::BUTTON)));
        }
        let counts = head.right() - space::GAP;
        let mut right = counts;
        for says in self.counted().iter().rev() {
            right -= WORDS.measure(says, text::SIDE).x + space::EDGE;
        }
        for (index, pin) in self.pins.iter().enumerate().rev() {
            let wide = WORDS.measure(&pin.name, text::SIDE).x + WORDS.measure(&after_name(pin), text::SIDE).x;
            // They leave the middle of the head to what it says at the left.
            if right - wide < head.center().x {
                break;
            }
            right -= wide;
            parts.push((Part::Pin(index), Rect::new(right, head.y, wide, head.height)));
            right -= space::EDGE;
        }
        Right { parts, counts, free: right }
    }

    /// What happened how often.
    fn counted(&self) -> Vec<String> {
        let names = ["breakpoints", "script changed"];
        let said = names.iter().zip(self.counts).filter(|(_, count)| *count > 0);
        said.map(|(name, count)| format!("{name} {count}")).collect()
    }

    fn part_at(&self, bounds: Rect, point: Vec2) -> Option<Part> {
        self.right(bounds).parts.into_iter().find(|(_, area)| area.contains(point)).map(|(part, _)| part)
    }

    fn can(&self, part: Part) -> bool {
        match part {
            Part::Before => self.place.can_go && self.graph.next(false).is_some(),
            Part::After => self.place.can_go && self.graph.next(true).is_some(),
            Part::Pin(_) | Part::Close => true,
        }
    }

    fn press(&mut self, part: Part) {
        match part {
            Part::Before | Part::After => {
                if let Some(moment) = self.graph.next(part == Part::After) {
                    self.go(moment);
                }
            }
            Part::Pin(index) => self.unpins.extend(self.pins.get(index).map(|pin| pin.name.clone())),
            Part::Close => self.is_closed = true,
        }
    }

    /// Where it is, and how far that is from the newest moment.
    fn says(&self) -> (String, String) {
        let (unit, at) = (self.place.of.unit(), self.at());
        if !self.is_back() {
            return (format!("{unit} {at}"), String::new());
        }
        let left = self.place.newest - at;
        let far = if self.place.of == Of::Game {
            format!("{:.1} s", left as f64 / TICKS)
        } else {
            counted(left as usize, unit)
        };
        (format!("{unit} {at} of {}", self.place.newest), format!("{far} before the newest"))
    }
}

/// What stands behind the name of a pinned value.
fn after_name(pin: &Pinned) -> String {
    if pin.says.is_empty() { " pinned".to_owned() } else { format!(" {}", pin.says) }
}

fn place_of(tools: &Tools, game: Option<(u64, u64, u64)>) -> Place {
    let debug = &tools.debug;
    let view = debug.timeline_view();
    if let Some((oldest, newest, at)) = game {
        // A tick that an error ended is not among those that are kept.
        let newest = newest.max(oldest).max(at);
        return Place { of: Of::Game, oldest, newest, at, can_go: newest > oldest };
    }
    if let Some(total) = debug.timeline_total_steps() {
        let can_go = debug.is_stopped() && total > 0 && view.reverse_available;
        return Place { of: Of::Steps, oldest: 0, newest: total, at: view.step.min(total), can_go };
    }
    let can_go = debug.is_stopped() && view.is_scrubbable();
    Place { of: Of::Ticks, oldest: view.oldest, newest: view.newest, at: view.current, can_go }
}

/// The ticks that the debugger kept, with both ends. Without any that it named it has all of them.
fn kept(tools: &Tools, place: Place) -> Vec<f64> {
    let ticks = &tools.debug.timeline_view().ticks;
    if ticks.is_empty() {
        return Vec::new();
    }
    let mut all: Vec<u64> = ticks.iter().copied().chain([place.oldest, place.newest]).collect();
    all.sort_unstable();
    all.dedup();
    all.into_iter().map(|tick| tick as f64).collect()
}

/// What happened, from the marks of the run and from those of the debugger.
fn marks(tools: &Tools, of: Of) -> Vec<TimeMark> {
    let mut marks: Vec<TimeMark> = Vec::new();
    for mark in tools.debug.ribbon().marks() {
        let (says, ink, is_line) = match mark.kind {
            MarkKind::Key => ("key press", Tone::Neutral.into(), false),
            MarkKind::Print => ("print", Tone::Info.into(), false),
            MarkKind::Breakpoint => ("breakpoint", Tone::Danger.into(), false),
            MarkKind::Reload => ("script changed", Ink::Kind(Family::Script), true),
            MarkKind::Crash => ("error", Tone::Danger.into(), true),
        };
        marks.push(TimeMark { at: mark.position as f64, ink, says: says.to_owned(), is_line });
    }
    if of == Of::Game {
        return marks;
    }
    for marker in &tools.debug.timeline_view().markers {
        let at = if of == Of::Steps { marker.step } else { marker.tick } as f64;
        let (says, ink) = match marker.kind {
            MarkerKind::Reload => ("script changed", Ink::Kind(Family::Script)),
            MarkerKind::Diverged => ("ran another way", Tone::Warning.into()),
            MarkerKind::Other => ("marker", Tone::Neutral.into()),
        };
        // Both know of a script that changed.
        if marks.iter().any(|mark| mark.is_line && mark.at == at && mark.says == says) {
            continue;
        }
        let says = if marker.detail.is_empty() { says.to_owned() } else { format!("{says}, {}", marker.detail) };
        marks.push(TimeMark { at, ink, says, is_line: true });
    }
    marks
}

impl Widget for TimeTravel {
    fn measure(&self, _font: &Font, available: Vec2) -> Vec2 {
        Vec2::new(available.x, self.whole())
    }

    fn focusable(&self) -> bool {
        self.place.can_go
    }

    /// The code keeps the keyboard when somebody drags the hand.
    fn leaves_focus(&self) -> bool {
        true
    }

    fn cursor(&self, bounds: Rect, point: Vec2) -> Option<Cursor> {
        if let Some(part) = self.part_at(bounds, point) {
            return self.can(part).then_some(Cursor::Pointer);
        }
        self.graph.cursor(self.plot(bounds), point).filter(|_| self.place.can_go)
    }

    fn tooltip_at(&self, bounds: Rect, point: Vec2) -> Option<String> {
        let Some(part) = self.part_at(bounds, point) else {
            return self.graph.tooltip_at(self.plot(bounds), point);
        };
        let kept = if self.place.of == Of::Ticks { "kept tick" } else { self.place.of.unit() };
        Some(match part {
            Part::Pin(index) => format!("Take {} out of the graph", self.pins.get(index)?.name),
            Part::Before => format!("Previous {kept}"),
            Part::After => format!("Next {kept}"),
            Part::Close => "Close. Run > Time Travel shows it again.".to_owned(),
        })
    }

    fn paint(&self, ctx: &mut Paint<'_>) {
        let (t, bounds) = (ctx.theme, ctx.bounds);
        ctx.canvas.fill_rect(bounds, t.bar());
        ctx.canvas.fill_rect(Rect::new(bounds.x, bounds.y, bounds.width, line::THIN), t.line());
        let head = Self::head(bounds);
        let Right { parts, counts, free } = self.right(bounds);
        let pointer = self.pointer.filter(|_| ctx.hovered);
        for &(part, area) in &parts {
            let is_over = pointer.is_some_and(|point| area.contains(point));
            let icon = match part {
                Part::Before => Icon::ARROW_LEFT,
                Part::After => Icon::ARROW_RIGHT,
                Part::Close => Icon::CLOSE,
                Part::Pin(index) => {
                    let pin = &self.pins[index];
                    let end = parts::word(ctx.canvas, &WORDS, area, &pin.name, text::SIDE, t.ink_by(pin.ink));
                    let rest = Rect::new(end, area.y, area.right() - end + 1.0, area.height);
                    let ink = if is_over { t.ink() } else { t.quiet() };
                    parts::word(ctx.canvas, &WORDS, rest, &after_name(pin), text::SIDE, ink);
                    continue;
                }
            };
            let state = State::over(is_over).unless_off(!self.can(part));
            parts::button(ctx.canvas, &WORDS, t, area, Face::icon(icon), Variant::Ghost, state);
        }
        let mut end = counts;
        for says in self.counted().iter().rev() {
            let room = Rect::new(head.x, head.y, end - head.x, head.height);
            end = parts::word_at_end(ctx.canvas, &WORDS, room, says, text::SIDE, t.quiet()) - space::EDGE;
        }

        let mut x = head.x;
        let (says, far) = self.says();
        let is_wrong = self.seen.is_some_and(|seen| seen.is_wrong);
        let ink = match (is_wrong, self.is_back()) {
            (true, false) => t.wrong(),
            (_, true) => t.held(),
            _ => t.quiet(),
        };
        let words = [("Time Travel", parts::bold(), t.ink()), (&says, &*WORDS, ink), (&far, &*WORDS, t.quiet())];
        for (at, (said, font, ink)) in words.into_iter().enumerate() {
            let size = if at == 0 { text::NAME } else { text::SIDE };
            // What there is no room for is left out, the last words first.
            if said.is_empty() || (at > 0 && x + font.measure(said, size).x > free) {
                break;
            }
            let room = Rect::new(x, head.y, (free - x).max(0.0), head.height);
            x = parts::word(ctx.canvas, font, room, said, size, ink) + space::EDGE;
        }
        let plot = self.plot(bounds);
        self.graph.paint(&mut Paint { canvas: &mut *ctx.canvas, font: &WORDS, bounds: plot, ..*ctx });
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) {
        let bounds = ctx.bounds;
        match &event.event {
            InputEvent::MouseMotion(point) => {
                let under = |at: Option<Vec2>| at.and_then(|at| self.part_at(bounds, at));
                if under(self.pointer) != under(Some(*point)) {
                    ctx.redraw();
                }
                self.pointer = Some(*point);
            }
            InputEvent::Pointer(pointer) if pointer.phase == Phase::Down && pointer.button == MouseButton::Left => {
                if let Some(part) = self.part_at(bounds, pointer.position) {
                    if self.can(part) {
                        self.press(part);
                    }
                    ctx.consume();
                    ctx.redraw();
                    return;
                }
                if !self.place.can_go || !self.plot(bounds).contains(pointer.position) {
                    return;
                }
            }
            InputEvent::Key { .. } if !self.place.can_go => return,
            _ => {}
        }
        let plot = self.plot(bounds);
        let mut child = ctx.nested(plot);
        self.graph.event(&mut child, event);
        let went = child.take_actions().contains(&Action::Changed);
        ctx.absorb(child);
        if went {
            // The program follows the hand while it is dragged.
            self.go(self.graph.at());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::ribbon::GameTime;

    /// The panel used to say "Tick 0" at an error, because it asked the debugger, which has no ticks of a game.
    #[test]
    fn the_ticks_of_a_game_are_shown_while_a_debugger_looks_into_it() {
        let mut tools = Tools::new();
        // With an input that ends at once the session would be over at some moment of the test.
        let _connection = tools.debug.attach_silent_game();
        let mut panel = TimeTravel::new();
        panel.show_game(Some((100, 498, 499)));
        panel.sync_from_tools(&tools);
        let place = panel.place;
        assert_eq!((place.of, place.oldest, place.at, place.newest), (Of::Game, 100, 499, 499));
        assert!(!panel.is_there(), "it comes when the game is held");
        tools.debug.ribbon_mut().set_game(Some(GameTime { oldest: 100, tick: 498, is_held: true }));
        panel.sync_from_tools(&tools);
        assert!(panel.is_there(), "and stays after a step back, for the next one");
        assert_eq!(panel.graph.next(false), Some(498.0), "what Step Back asks the game for");

        panel.go(300.0);
        assert_eq!(panel.apply_to_tools(&mut tools), Vec::new());
        panel.sync_from_tools(&tools);
        assert_eq!((panel.at(), tools.debug.ribbon_mut().take_engine_target()), (300, Some(300)), "the game goes there");
        // The error ended tick 499, so the game can go back to 498 at the latest.
        assert_eq!(panel.says(), ("tick 300 of 498".to_owned(), "3.3 s before the newest".to_owned()));

        panel.show_game(None);
        panel.sync_from_tools(&tools);
        assert_eq!((panel.is_there(), panel.place.at), (false, 0), "a game without a history");
    }

    #[test]
    fn the_head_says_what_happened_and_what_is_pinned() {
        let mut tools = Tools::new();
        let debug = &mut tools.debug;
        for (kind, position) in [(MarkKind::Key, 3), (MarkKind::Breakpoint, 5), (MarkKind::Breakpoint, 9), (MarkKind::Reload, 7)] {
            debug.ribbon_mut().push(kind, position);
        }
        for name in ["vy", "state"] {
            assert!(debug.pins_mut().pin(name));
        }
        for (position, vy) in [(1, "0"), (2, "7.27")] {
            debug.pins_mut().record(position, |name| Some(if name == "vy" { vy } else { "jumping" }));
        }
        let mut panel = TimeTravel::new();
        panel.show_game(Some((1, 600, 600)));
        assert!(panel.is_behind(&tools) && !panel.is_there());
        panel.sync_from_tools(&tools);
        assert!(!panel.is_behind(&tools) && panel.is_there());
        assert_eq!(panel.counted(), ["breakpoints 2", "script changed 1"]);
        let shown: Vec<_> = panel.pins.iter().map(|pin| format!("{}{}", pin.name, after_name(pin))).collect();
        assert_eq!(shown, ["vy pinned", "state jumping"]);

        let bounds = Rect::new(0.0, 0.0, 1400.0, panel.whole());
        let parts = panel.right(bounds).parts;
        let place = |wanted| parts.iter().find(|(part, _)| *part == wanted).expect("a part").1;
        assert!(place(Part::Pin(0)).right() < place(Part::Pin(1)).x);
        assert!(place(Part::Pin(1)).right() < place(Part::Before).x && place(Part::Close).right() < bounds.right());
        panel.press(Part::Pin(1));
        panel.press(Part::After);
        panel.apply_to_tools(&mut tools);
        let left: Vec<_> = tools.debug.pins().rows().iter().map(|pin| pin.name().to_owned()).collect();
        assert_eq!((left, tools.debug.ribbon_mut().take_engine_target()), (vec!["vy".to_owned()], None), "there is nothing after the newest");
        assert!(!panel.take_closed());
        panel.press(Part::Close);
        assert!(panel.has_actions() && panel.take_closed() && !panel.has_actions());
    }
}
