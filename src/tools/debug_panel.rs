//! The view Run and Debug of the side panel, after sheet 7 of the look: how the program is, what changed since the last stop,
//! the values, the call stack and the breakpoints, all in one list of Horizon UI.
//!
//! It owns no session. The host copies what the debugger knows with [`DebugPanel::sync_from_tools`], and what is pressed comes
//! back as [`DebugViewAction`]s, which [`apply_debug_actions`] carries out.

mod actions;
mod rows;
mod seen;
#[cfg(test)]
mod tests;

use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::LazyLock;

use glam::Vec2;
use horizon_core::Rect;
use horizon_graphics::Font;
use horizon_input::{Event, InputEvent, Key, MouseButton, Phase};
use horizon_ui::lists::{LineList, LinePart};
use horizon_ui::look::parts::{self, Face, Variant};
use horizon_ui::look::{State, height, space, text};
use horizon_ui::theme::Tone;
use horizon_ui::{Action, ContextMenuEntry, Cursor, EventCtx, Paint, Theme, Widget};

pub use actions::{DebugViewAction, apply_debug_actions};
pub use seen::Start;

use crate::bridge::AppAction;
use crate::settings::keys_shown;
use crate::tools::Tools;
use crate::tools::debug::{StopField, is_unset};
use rows::{Folds, Row, Tool};
use seen::Seen;

static WORDS: LazyLock<Font> = LazyLock::new(Font::ui);

/// So many lines of a fault are shown, the tooltip has all of it.
const MOST_LINES: usize = 8;

/// What is typed into a line of the panel.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Target {
    NewWatch,
    Watch(usize),
    Value { holder: i32, name: String },
    Stop { path: PathBuf, line: u32, field: StopField },
}

/// The buttons between the head and the list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Offer {
    Start,
    Run,
    Fix,
    Patch,
    Abandon,
}

impl Offer {
    fn face(self) -> (Face<'static>, Variant) {
        match self {
            Self::Start => (Face::text("Start Debugging"), Variant::Go),
            Self::Run => (Face::text("Run Without Debugging"), Variant::Secondary),
            Self::Fix => (Face::text("Fix and Resume"), Variant::Go),
            Self::Patch => (Face::text("Go On With a Value..."), Variant::Secondary),
            Self::Abandon => (Face::text("Abandon"), Variant::Secondary),
        }
    }

    const fn tip(self) -> &'static str {
        match self {
            Self::Start => "Start the program and stop at the breakpoints (F5)",
            Self::Run => "Start the program without the debugger (Ctrl+F5)",
            Self::Fix => "Take the text of the editor into the program and run it again (Ctrl+S)",
            Self::Patch => "Give the failed expression a value and go on from there",
            Self::Abandon => "Leave what was running when it failed and go on after it",
        }
    }

    fn does(self) -> Does {
        let command = |id: &str| Does::App(AppAction::RunCommand(id.to_owned()));
        match self {
            Self::Start => command("debug.continue"),
            Self::Run => command("run.without_debugging"),
            Self::Fix => Does::Debug(DebugViewAction::FixAndResume),
            // The console takes the expression.
            Self::Patch => command("debug.patch_fault"),
            Self::Abandon => Does::Debug(DebugViewAction::AbandonEntry),
        }
    }
}

enum Does {
    App(AppAction),
    Debug(DebugViewAction),
}

/// Where everything is.
struct Places {
    head: Rect,
    /// The lines of a fault.
    fault: Vec<(Rect, String)>,
    offers: Vec<(Offer, Rect)>,
    list: Rect,
}

pub struct DebugPanel {
    seen: Seen,
    starts: Vec<Start>,
    folds: Folds,
    list: LineList,
    /// What the lines stand for, and what their icons do.
    rows: Vec<Row>,
    tools: Vec<Vec<Tool>>,
    typed: Option<Target>,
    pointer: Option<Vec2>,
    /// The line whose menu is open.
    asked: RefCell<Option<Row>>,
    view_actions: Vec<DebugViewAction>,
    app_actions: Vec<AppAction>,
}

impl Default for DebugPanel {
    fn default() -> Self {
        Self::new()
    }
}

impl DebugPanel {
    pub fn new() -> Self {
        let mut panel = Self {
            seen: Seen::default(),
            starts: Vec::new(),
            folds: Folds::default(),
            list: LineList::new("").with_heads_apart(),
            rows: Vec::new(),
            tools: Vec::new(),
            typed: None,
            pointer: None,
            asked: RefCell::new(None),
            view_actions: Vec::new(),
            app_actions: Vec::new(),
        };
        panel.make_lines();
        panel
    }

    /// Copies what the debugger knows. True when that is something else than before.
    pub fn sync_from_tools(&mut self, tools: &Tools) -> bool {
        self.take(Seen::of(tools))
    }

    /// Whether a game was held, let go or sent to another moment since the last look. Its debugger says no word of that.
    pub fn is_behind_game(&self, tools: &Tools) -> bool {
        let debug = &tools.debug;
        debug.is_game() && (self.seen.is_held != debug.is_held_game() || self.seen.position != seen::position(debug))
    }

    fn take(&mut self, seen: Seen) -> bool {
        if seen == self.seen {
            return false;
        }
        self.seen = seen;
        self.make_lines();
        true
    }

    /// What F5 can start.
    pub fn set_starts(&mut self, starts: Vec<Start>) {
        if starts != self.starts {
            self.starts = starts;
            self.make_lines();
        }
    }

    pub fn set_code_font(&mut self, font: Font) {
        self.list.set_code_font(font);
    }

    pub fn drain_actions(&mut self) -> Vec<DebugViewAction> {
        std::mem::take(&mut self.view_actions)
    }

    /// Carries out what was pressed, and answers with what the app has to do.
    pub fn apply_to_tools(&mut self, tools: &mut Tools) -> Vec<AppAction> {
        let mut out = std::mem::take(&mut self.app_actions);
        let actions = self.drain_actions();
        if !actions.is_empty() {
            apply_debug_actions(tools, actions, &mut out);
            self.sync_from_tools(tools);
        }
        out
    }

    /// Whether something was pressed that is not carried out yet.
    pub fn has_actions(&self) -> bool {
        !self.view_actions.is_empty() || !self.app_actions.is_empty()
    }

    fn make_lines(&mut self) {
        let before = std::mem::take(&mut self.rows);
        let mut lines = Vec::new();
        self.tools.clear();
        for made in rows::made(&self.seen, &self.starts, &self.folds) {
            self.rows.push(made.row);
            self.tools.push(made.tools);
            lines.push(made.line);
        }
        let rows = &self.rows;
        self.list.change_lines(lines, |at| before.get(at).and_then(|old| rows.iter().position(|row| row.is(old))));
        // The debugger has other numbers for its values at each stop.
        if let Some(Target::Value { holder, .. }) = &mut self.typed
            && let Some(Row::Variable { holder: now, .. }) = self.list.edited().and_then(|at| self.rows.get(at))
        {
            *holder = *now;
        }
        // The function that is looked at is chosen as long as somebody chooses nothing else.
        if self.list.chosen().is_none_or(|at| matches!(self.rows[at], Row::Frame(_))) {
            let frame = self.seen.frame;
            self.list.mark(self.rows.iter().position(|row| matches!(row, Row::Frame(at) if *at == frame)));
        }
    }

    /// Forgets what was typed into, once the list has no field any more.
    fn typing_ended(&mut self) {
        if !self.list.is_editing() {
            self.typed = None;
            if std::mem::take(&mut self.folds.adds_watch) {
                self.make_lines();
            }
        }
    }

    fn places(&self, bounds: Rect) -> Places {
        let head = Rect::new(bounds.x, bounds.y, bounds.width, height::HEAD);
        let room = Rect::new(bounds.x + space::EDGE, head.bottom(), (bounds.width - space::EDGE * 2.0).max(0.0), 0.0);
        let mut y = room.y;
        let mut fault = Vec::new();
        if let Some(said) = self.seen.fault() {
            let high = WORDS.line_height(text::NAME).round();
            let lines = WORDS.wrap(said, text::NAME, room.width);
            let many = lines.len();
            for (at, line) in lines.into_iter().take(MOST_LINES).enumerate() {
                let is_last = at + 1 == MOST_LINES && many > MOST_LINES;
                // The last one has the rest, which ends with dots.
                let shown = if is_last { &said[line.start..] } else { &said[line] };
                fault.push((Rect::new(room.x, y, room.width, high), shown.trim().replace('\n', " ")));
                y += high;
            }
            y += space::INNER;
        }
        let offered: &[Offer] = match (self.seen.fault().is_some(), self.seen.is_debugging()) {
            // A running game takes a script when it is saved, so there is nothing to fix from here.
            (true, _) if self.seen.is_game => &[Offer::Patch, Offer::Abandon],
            (true, _) if self.seen.is_hidl => &[Offer::Fix, Offer::Patch, Offer::Abandon],
            (_, true) => &[],
            (_, false) => &[Offer::Start, Offer::Run],
        };
        let mut offers = Vec::new();
        let mut x = room.x;
        for &offer in offered {
            let (face, variant) = offer.face();
            let wide = parts::button_width(&WORDS, face, variant).min(room.width);
            if x > room.x && x + wide > room.right() {
                x = room.x;
                y += height::BUTTON + space::NEAR;
            }
            offers.push((offer, Rect::new(x, y, wide, height::BUTTON)));
            x += wide + space::NEAR;
        }
        if !offers.is_empty() {
            y += height::BUTTON + space::GAP;
        }
        Places { head, fault, offers, list: Rect::new(bounds.x, y, bounds.width, (bounds.bottom() - y).max(0.0)) }
    }

    fn asks(&mut self, action: DebugViewAction) {
        self.view_actions.push(action);
    }

    /// Lets somebody type into a line, if there is something to type in it.
    fn type_into(&mut self, row: &Row, field: StopField) {
        let (target, part, said, hint) = match row {
            Row::NewWatch | Row::Head(_) => {
                self.folds.adds_watch = true;
                self.folds.parts.remove(&rows::Part::Watch);
                self.make_lines();
                (Target::NewWatch, LinePart::Name, String::new(), "me.body.position.y")
            }
            Row::Watch { index, expression, .. } => (Target::Watch(*index), LinePart::Name, expression.clone(), ""),
            Row::Variable { holder, value, .. } => {
                let said = if is_unset(&value.value, value.type_name.as_deref()) { String::new() } else { value.value.clone() };
                (Target::Value { holder: *holder, name: value.name.clone() }, LinePart::Value, said, "")
            }
            Row::Stop { path, line, .. } => {
                let stop = self.seen.stops.iter().find(|stop| stop.path == *path && stop.line == *line);
                let said = stop.map(|stop| field.text_in(stop)).unwrap_or_default();
                (Target::Stop { path: path.clone(), line: *line, field }, LinePart::Value, said, field.hint())
            }
            _ => return,
        };
        let is_new = target == Target::NewWatch;
        let is_it = |other: &Row| if is_new { matches!(other, Row::NewWatch) } else { other.is(row) };
        if let Some(at) = self.rows.iter().position(is_it) {
            self.typed = Some(target);
            self.list.edit(at, part, &said, hint);
        }
    }

    fn typed(&mut self, said: String) {
        let action = match self.typed.take() {
            Some(Target::NewWatch) => DebugViewAction::AddWatch(said),
            Some(Target::Watch(index)) => DebugViewAction::EditWatch { index, expression: said },
            Some(Target::Value { holder, name }) => DebugViewAction::SetVariable { reference: holder, name, value: said },
            Some(Target::Stop { path, line, field }) => DebugViewAction::SetStopField { path, line, field, text: said },
            None => return,
        };
        self.asks(action);
    }

    /// Takes a line away, if it is one that somebody put there.
    fn remove(&mut self, row: &Row) {
        match row {
            Row::Watch { index, .. } => self.asks(DebugViewAction::RemoveWatch(*index)),
            Row::Stop { path, line, .. } => self.asks(DebugViewAction::RemoveBreakpoint { path: path.clone(), line: *line }),
            Row::Watched { id } => self.asks(DebugViewAction::IgnoreChanges(id.clone())),
            _ => {}
        }
    }

    /// A line was pressed, or its arrow or its point.
    fn pressed(&mut self, at: usize, is_switch: bool) {
        let Some(row) = self.rows.get(at).cloned() else { return };
        match &row {
            Row::Head(part) => {
                toggle(&mut self.folds.parts, *part);
                self.make_lines();
            }
            Row::Outside(first) => {
                toggle(&mut self.folds.outside, *first);
                self.make_lines();
            }
            Row::Start(at) => self.app_actions.push(AppAction::RunCommand(format!("run.select_target:{}", at + 1))),
            Row::Scope { reference, .. } => self.asks(DebugViewAction::ToggleValue(*reference)),
            Row::Variable { value, .. } if value.reference > 0 => self.asks(DebugViewAction::ToggleValue(value.reference)),
            Row::NewWatch => self.type_into(&row, StopField::Condition),
            Row::Thread(id) => self.asks(DebugViewAction::SelectThread(*id)),
            Row::Frame(at) => self.asks(DebugViewAction::SelectFrame(*at)),
            Row::Stop { path, line, .. } if is_switch => {
                self.asks(DebugViewAction::ToggleBreakpointEnabled { path: path.clone(), line: *line });
            }
            Row::Stop { path, shown, .. } => {
                self.asks(DebugViewAction::OpenLocation { path: path.clone(), line: *shown as usize, column: 0 });
            }
            Row::Watched { id } if is_switch => self.asks(DebugViewAction::IgnoreChanges(id.clone())),
            Row::Filter { id, is_on } => self.asks(DebugViewAction::SetExceptionFilter { id: id.clone(), on: !is_on }),
            _ => {}
        }
    }

    fn tool_pressed(&mut self, at: usize, which: usize) {
        let (Some(row), Some(&tool)) = (self.rows.get(at).cloned(), self.tools.get(at).and_then(|tools| tools.get(which))) else {
            return;
        };
        match (tool, &row) {
            (Tool::AddWatch | Tool::Edit, _) => self.type_into(&row, StopField::Condition),
            (Tool::Remove, _) => self.remove(&row),
            (Tool::StopAtChanges, Row::Variable { holder, value, .. }) => {
                self.asks(DebugViewAction::StopAtChanges { reference: *holder, name: value.name.clone() });
            }
            (Tool::StopAtChanges, _) => {}
            (Tool::AllOn, _) => self.asks(DebugViewAction::EnableAllBreakpoints),
            (Tool::AllOff, _) => self.asks(DebugViewAction::DisableAllBreakpoints),
            (Tool::RemoveAll, _) => self.asks(DebugViewAction::RemoveAllBreakpoints),
        }
    }

    /// Runs the list with a context of its own and answers to what it says.
    fn with_list(&mut self, ctx: &mut EventCtx, bounds: Rect, run: impl FnOnce(&mut LineList, &mut EventCtx)) -> bool {
        let mut child = ctx.nested(bounds);
        run(&mut self.list, &mut child);
        let actions = child.take_actions();
        let is_taken = ctx.absorb(child);
        for action in actions {
            if let Some((at, which)) = LineList::tool(&action) {
                self.tool_pressed(at, which);
                continue;
            }
            match action {
                Action::Selected(at) => self.pressed(at, false),
                Action::Command(at) => self.pressed(at as usize, true),
                Action::Submitted(said) => self.typed(said),
                _ => {}
            }
        }
        self.typing_ended();
        is_taken
    }

    /// What can be copied of a line.
    fn said(row: &Row) -> Option<String> {
        match row {
            Row::Variable { value, .. } => Some(value.value.clone()),
            Row::Watch { value, .. } => Some(value.clone()),
            _ => None,
        }
    }

    /// The keys for the chosen line.
    fn key(&mut self, ctx: &mut EventCtx, event: &Event) -> bool {
        let InputEvent::Key { key, down: true, .. } = event.event else {
            return false;
        };
        let Some(row) = self.list.chosen().and_then(|at| self.rows.get(at).cloned()) else {
            return false;
        };
        match key {
            Key::F2 => self.type_into(&row, StopField::Condition),
            Key::Delete => self.remove(&row),
            Key::C if event.modifiers.primary() => match Self::said(&row) {
                Some(said) => ctx.copy_text(said),
                None => return false,
            },
            _ => return false,
        }
        true
    }

    fn menu(&self, row: Option<&Row>) -> Vec<ContextMenuEntry> {
        let entry = |id: &str, label: &str| ContextMenuEntry::new(id, label);
        let mut menu = match row {
            Some(Row::Variable { value, .. }) => {
                let mut menu = vec![
                    entry("edit", "Set Value...").with_icon("edit").with_shortcut("F2"),
                    entry("copy", "Copy Value").with_icon("copy").with_shortcut(keys_shown("Ctrl+C")),
                    entry("watch", "Watch").with_icon("add"),
                ];
                if self.seen.is_hidl {
                    menu.extend([
                        entry("changes", "Stop When It Changes").with_icon("debug-breakpoint-data"),
                        entry("why", &format!("Why Is {} This?", value.name)).with_icon("question").with_separator_before(true),
                        entry("pin", "Pin Graph").with_icon("pinned"),
                    ]);
                }
                menu
            }
            Some(Row::Change { .. }) if self.seen.is_hidl => vec![
                entry("why", "Why Did It Change?").with_icon("question"),
                entry("pin", "Pin Graph").with_icon("pinned"),
            ],
            Some(Row::Watch { .. }) => vec![
                entry("edit", "Change...").with_icon("edit").with_shortcut("F2"),
                entry("copy", "Copy Value").with_icon("copy").with_shortcut(keys_shown("Ctrl+C")),
                entry("remove", "Remove").with_icon("close").with_shortcut("Delete"),
                entry("remove-watches", "Remove All"),
            ],
            Some(Row::Frame(_)) => vec![entry("copy-stack", "Copy Call Stack").with_icon("copy")],
            Some(Row::Stop { is_on, .. }) => {
                let mut menu = vec![entry("switch", if *is_on { "Disable" } else { "Enable" })];
                menu.extend(StopField::ALL.map(|field| entry(field.name(), field.entry())));
                menu.extend([
                    entry("remove", "Remove").with_icon("close").with_shortcut("Delete"),
                    entry("all-on", "Enable All").with_separator_before(true),
                    entry("all-off", "Disable All"),
                    entry("remove-stops", "Remove All"),
                ]);
                menu
            }
            Some(Row::Watched { .. }) => vec![entry("remove", "Remove").with_icon("close").with_shortcut("Delete")],
            _ => Vec::new(),
        };
        if self.seen.is_stopped() {
            let label = if self.seen.is_hex { "Show Numbers in Decimal" } else { "Show Numbers in Hexadecimal" };
            menu.push(entry("hex", label).with_separator_before(!menu.is_empty()));
        }
        menu
    }
}

fn toggle<T: std::hash::Hash + Eq>(set: &mut std::collections::HashSet<T>, what: T) {
    if !set.remove(&what) {
        set.insert(what);
    }
}

impl Widget for DebugPanel {
    fn theme_changed(&mut self, theme: &Theme) {
        self.list.theme_changed(theme);
    }

    fn measure(&self, _font: &Font, available: Vec2) -> Vec2 {
        available
    }

    fn focusable(&self) -> bool {
        true
    }

    fn accepts_text(&self) -> bool {
        self.list.accepts_text()
    }

    fn accepts_scroll(&self) -> bool {
        true
    }

    fn can_autoscroll_at(&self, bounds: Rect, point: Vec2) -> (bool, bool) {
        self.list.can_autoscroll_at(self.places(bounds).list, point)
    }

    fn autoscroll_at(&mut self, bounds: Rect, anchor: Vec2, delta_px: Vec2) -> bool {
        let list = self.places(bounds).list;
        self.list.autoscroll_at(list, anchor, delta_px)
    }

    fn cursor(&self, bounds: Rect, point: Vec2) -> Option<Cursor> {
        let places = self.places(bounds);
        if places.offers.iter().any(|(_, area)| area.contains(point)) {
            return Some(Cursor::Pointer);
        }
        self.list.cursor(places.list, point)
    }

    fn tooltip_at(&self, bounds: Rect, point: Vec2) -> Option<String> {
        let places = self.places(bounds);
        if let Some((offer, _)) = places.offers.iter().find(|(_, area)| area.contains(point)) {
            return Some(keys_shown(offer.tip()));
        }
        if places.fault.len() == MOST_LINES && places.fault.iter().any(|(area, _)| area.contains(point)) {
            return self.seen.fault.clone();
        }
        self.list.tooltip_at(places.list, point)
    }

    fn context_menu_at(&self, bounds: Rect, point: Vec2) -> Vec<ContextMenuEntry> {
        let row = self.list.at(self.places(bounds).list, point).and_then(|at| self.rows.get(at));
        *self.asked.borrow_mut() = row.cloned();
        self.menu(row)
    }

    fn on_context_menu_action(&mut self, id: &str, ctx: &mut EventCtx) -> bool {
        let row = self.asked.take();
        match (id, &row) {
            ("copy-stack", _) => self.asks(DebugViewAction::CopyCallStack),
            ("hex", _) => self.asks(DebugViewAction::ToggleHexLocals),
            ("all-on", _) => self.asks(DebugViewAction::EnableAllBreakpoints),
            ("all-off", _) => self.asks(DebugViewAction::DisableAllBreakpoints),
            ("remove-stops", _) => self.asks(DebugViewAction::RemoveAllBreakpoints),
            ("remove-watches", _) => self.asks(DebugViewAction::ClearWatches),
            ("remove", Some(row)) => self.remove(row),
            ("edit", Some(row)) => {
                self.type_into(row, StopField::Condition);
                ctx.focus();
            }
            ("copy", Some(row)) => {
                if let Some(said) = Self::said(row) {
                    ctx.copy_text(said);
                }
            }
            ("watch", Some(Row::Variable { value, .. })) => self.asks(DebugViewAction::AddWatch(value.name.clone())),
            ("changes", Some(Row::Variable { holder, value, .. })) => {
                self.asks(DebugViewAction::StopAtChanges { reference: *holder, name: value.name.clone() });
            }
            ("why", Some(Row::Variable { value, .. })) => self.asks(DebugViewAction::AskWhy(value.name.clone())),
            ("why", Some(Row::Change { name })) => self.asks(DebugViewAction::AskWhy(name.clone())),
            ("pin", Some(Row::Variable { value, .. })) => self.asks(DebugViewAction::PinValue(value.name.clone())),
            ("pin", Some(Row::Change { name })) => self.asks(DebugViewAction::PinValue(name.clone())),
            ("switch", Some(Row::Stop { path, line, .. })) => {
                self.asks(DebugViewAction::ToggleBreakpointEnabled { path: path.clone(), line: *line });
            }
            (field, Some(row)) if StopField::of(field).is_some() => {
                self.type_into(row, StopField::of(field).unwrap_or(StopField::Condition));
                ctx.focus();
            }
            _ => return false,
        }
        ctx.redraw();
        true
    }

    fn tick(&mut self, ctx: &mut EventCtx, dt: f32) {
        let list = self.places(ctx.bounds).list;
        self.with_list(ctx, list, |list, child| list.tick(child, dt));
    }

    fn paint(&self, ctx: &mut Paint<'_>) {
        let t = ctx.theme;
        let places = self.places(ctx.bounds);
        let mut room = Rect::new(
            places.head.x + space::EDGE,
            places.head.y,
            (places.head.width - space::EDGE * 2.0).max(0.0),
            places.head.height,
        );
        if let Some(position) = &self.seen.position {
            let from = parts::word_at_end(ctx.canvas, &WORDS, room, position, text::SIDE, t.quiet());
            room.width = (from - space::GAP - room.x).max(0.0);
        }
        let (says, ink) = match self.seen.says() {
            Some((says, Tone::Neutral)) => (says, t.quiet()),
            Some((says, tone)) => (says, t.ink_of(tone)),
            None => ("Run and Debug", t.ink()),
        };
        parts::word(ctx.canvas, parts::bold(), room, says, text::NAME, ink);
        for (area, line) in &places.fault {
            parts::word(ctx.canvas, &WORDS, *area, line, text::NAME, t.ink());
        }
        let pointer = self.pointer.filter(|_| ctx.hovered);
        for &(offer, area) in &places.offers {
            let (face, variant) = offer.face();
            let state = State::over(pointer.is_some_and(|point| area.contains(point)));
            parts::button(ctx.canvas, &WORDS, t, area, face, variant, state);
        }
        self.list.paint(&mut Paint { canvas: &mut *ctx.canvas, font: &WORDS, bounds: places.list, ..*ctx });
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) {
        let places = self.places(ctx.bounds);
        let offer = |point: Vec2| places.offers.iter().find(|(_, area)| area.contains(point)).map(|(offer, _)| *offer);
        match &event.event {
            InputEvent::MouseMotion(point) => {
                if self.pointer.and_then(offer) != offer(*point) {
                    ctx.redraw();
                }
                self.pointer = Some(*point);
            }
            InputEvent::Pointer(pointer) if pointer.phase == Phase::Down && pointer.button == MouseButton::Left => {
                if let Some(offer) = offer(pointer.position) {
                    match offer.does() {
                        Does::App(action) => self.app_actions.push(action),
                        Does::Debug(action) => self.asks(action),
                    }
                    ctx.consume();
                    ctx.redraw();
                    return;
                }
            }
            InputEvent::Key { .. } if ctx.focused && !self.list.is_editing() => {
                if self.key(ctx, event) {
                    ctx.consume();
                    ctx.redraw();
                    return;
                }
            }
            _ => {}
        }
        if self.with_list(ctx, places.list, |list, child| list.event(child, event)) {
            ctx.redraw();
        }
    }
}
