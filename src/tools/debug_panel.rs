//! The view Run and Debug of the side panel, after sheet 7 of the look: how the program is, what changed since the last stop,
//! the values, the call stack and the breakpoints, all in one list of Horizon UI.
//!
//! It owns no session. The host copies what the debugger knows with [`Debugger::sync_from_tools`], and what is pressed comes
//! back as [`DebugViewAction`]s, which [`apply_debug_actions`] carries out.

mod actions;
mod rows;
mod seen;
#[cfg(test)]
mod tests;

use std::rc::Rc;

use horizon_input::{Key, Modifiers};
use horizon_ui::EventCtx;
use horizon_ui::controls::Tool as Button;
use horizon_ui::lists::LinePart;
use horizon_ui::look::Variant;
use horizon_ui::menus::MenuEntries;
use horizon_ui::view::{Asks, Parts, Rows, Said, Spot, View, ViewModel};

pub use actions::{DebugViewAction, apply_debug_actions};
pub use seen::Start;

use crate::bridge::AppAction;
use crate::settings::keys_shown;
use crate::tools::Tools;
use crate::tools::debug::{StopField, is_unset};
use rows::{Folds, Lines, Row, Tool};
use seen::Seen;

/// So many lines of a fault are shown, the tooltip has all of it.
const MOST_LINES: usize = 8;

// The parts of the view.
const HEAD: &str = "head";
const FAULT: &str = "fault";
const OFFERS: &str = "offers";
const LIST: &str = "list";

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
    const ALL: [Self; 5] = [Self::Start, Self::Run, Self::Fix, Self::Patch, Self::Abandon];

    const fn id(self) -> &'static str {
        match self {
            Self::Start => "start",
            Self::Run => "run",
            Self::Fix => "fix",
            Self::Patch => "patch",
            Self::Abandon => "abandon",
        }
    }

    fn button(self) -> Button {
        let (text, variant, tip) = match self {
            Self::Start => ("Start Debugging", Variant::Go, "Starts the program and breaks at breakpoints (F5)"),
            Self::Run => ("Run Without Debugging", Variant::Secondary, "Starts the program without the debugger (Ctrl+F5)"),
            Self::Fix => ("Fix and Resume", Variant::Go, "Applies the code in the editor to the program and runs the failed call again (Ctrl+S)"),
            Self::Patch => ("Continue with Value...", Variant::Secondary, "Replaces the result of the failed expression and continues"),
            Self::Abandon => ("Skip Failed Call", Variant::Secondary, "Ends the failed call and continues with the next one"),
        };
        Button::new(self.id(), text).with_variant(variant).with_tip(keys_shown(tip))
    }
}

/// How a program is and what it holds, as a view.
pub type DebugPanel = View<Debugger>;

/// What the panel shows and does.
pub struct Debugger {
    seen: Seen,
    starts: Vec<Start>,
    folds: Folds,
    lines: Rc<Lines>,
    chosen: Option<usize>,
    /// Which text of a breakpoint is typed.
    field: StopField,
    view_actions: Vec<DebugViewAction>,
    app_actions: Vec<AppAction>,
    asks: Asks,
}

impl Default for Debugger {
    fn default() -> Self {
        let mut panel = Self {
            seen: Seen::default(),
            starts: Vec::new(),
            folds: Folds::default(),
            lines: Rc::default(),
            chosen: None,
            field: StopField::Condition,
            view_actions: Vec::new(),
            app_actions: Vec::new(),
            asks: Asks::default(),
        };
        panel.make_lines();
        panel
    }
}

impl Debugger {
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

    fn row(&self, at: usize) -> Option<&Row> {
        self.lines.rows.get(at)
    }

    /// What is chosen goes along with its line, as the debugger has other numbers for its values at each stop.
    fn make_lines(&mut self) {
        let chosen = self.chosen.and_then(|at| self.row(at)?.id());
        let lines = Lines::of(&self.seen, &self.starts, &self.folds);
        self.chosen = chosen.and_then(|id| lines.place_of(id));
        // The function that is looked at is chosen as long as somebody chooses nothing else.
        if self.chosen.is_none_or(|at| matches!(lines.rows[at], Row::Frame(_))) {
            let frame = self.seen.frame;
            self.chosen = lines.rows.iter().position(|row| matches!(row, Row::Frame(at) if *at == frame));
        }
        self.lines = Rc::new(lines);
    }

    fn offers(&self) -> &'static [Offer] {
        match (self.seen.fault().is_some(), self.seen.is_debugging()) {
            // A running game takes a script when it is saved, so there is nothing to fix from here.
            (true, _) if self.seen.is_game => &[Offer::Patch, Offer::Abandon],
            (true, _) if self.seen.is_hidl => &[Offer::Fix, Offer::Patch, Offer::Abandon],
            (_, true) => &[],
            (_, false) => &[Offer::Start, Offer::Run],
        }
    }

    fn asks_for(&mut self, action: DebugViewAction) {
        self.view_actions.push(action);
    }

    fn runs(&mut self, command: &str) {
        self.app_actions.push(AppAction::RunCommand(command.to_owned()));
    }

    fn offer(&mut self, offer: Offer) {
        match offer {
            Offer::Start => self.runs("debug.continue"),
            Offer::Run => self.runs("run.without_debugging"),
            Offer::Fix => self.asks_for(DebugViewAction::FixAndResume),
            // The console takes the expression.
            Offer::Patch => self.runs("debug.patch_fault"),
            Offer::Abandon => self.asks_for(DebugViewAction::AbandonEntry),
        }
    }

    // --- What is typed into a line ---

    /// Lets somebody type into a line, if there is something to type in it.
    fn type_into(&mut self, row: &Row, field: StopField) {
        let (part, said, hint) = match row {
            Row::NewWatch | Row::Head(_) => {
                self.folds.adds_watch = true;
                self.folds.parts.remove(&rows::Part::Watch);
                self.make_lines();
                (LinePart::Name, String::new(), "me.body.position.y")
            }
            Row::Watch { expression, .. } => (LinePart::Name, expression.clone(), ""),
            Row::Variable { value, .. } => {
                let said = if is_unset(&value.value, value.type_name.as_deref()) { String::new() } else { value.value.clone() };
                (LinePart::Value, said, "")
            }
            Row::Stop { path, line, .. } => {
                let stop = self.seen.stops.iter().find(|stop| stop.path == *path && stop.line == *line);
                (LinePart::Value, stop.map(|stop| field.text_in(stop)).unwrap_or_default(), field.hint())
            }
            _ => return,
        };
        self.field = field;
        let id = if matches!(row, Row::Head(_)) { Row::NewWatch.id() } else { row.id() };
        if let Some(at) = id.and_then(|id| self.lines.place_of(id)) {
            self.chosen = Some(at);
            self.asks.write(LIST, at, part, said, hint);
        }
    }

    /// Something else was typed over a line. It is told where the value is now, not where it was when somebody began.
    fn wrote(&mut self, at: usize, said: String) {
        let action = match self.row(at) {
            Some(Row::NewWatch) => DebugViewAction::AddWatch(said),
            Some(Row::Watch { index, .. }) => DebugViewAction::EditWatch { index: *index, expression: said },
            Some(Row::Variable { holder, value, .. }) => {
                DebugViewAction::SetVariable { reference: *holder, name: value.name.clone(), value: said }
            }
            Some(Row::Stop { path, line, .. }) => {
                DebugViewAction::SetStopField { path: path.clone(), line: *line, field: self.field, text: said }
            }
            _ => return,
        };
        self.asks_for(action);
        self.typing_ended();
    }

    /// The line for a new expression is only there while somebody types it, once there is another one.
    fn typing_ended(&mut self) {
        if std::mem::take(&mut self.folds.adds_watch) {
            self.make_lines();
        }
    }

    // --- What is done with a line ---

    /// Takes a line away, if it is one that somebody put there.
    fn remove(&mut self, row: &Row) {
        match row {
            Row::Watch { index, .. } => self.asks_for(DebugViewAction::RemoveWatch(*index)),
            Row::Stop { path, line, .. } => self.asks_for(DebugViewAction::RemoveBreakpoint { path: path.clone(), line: *line }),
            Row::Watched { id } => self.asks_for(DebugViewAction::IgnoreChanges(id.clone())),
            _ => {}
        }
    }

    /// A line was pressed, or its arrow or its point.
    fn pressed(&mut self, at: usize, is_switch: bool) {
        let Some(row) = self.row(at).cloned() else { return };
        match &row {
            Row::Head(part) => {
                toggle(&mut self.folds.parts, *part);
                self.make_lines();
            }
            Row::Outside(first) => {
                toggle(&mut self.folds.outside, *first);
                self.make_lines();
            }
            Row::Start(at) => self.runs(&format!("run.select_target:{}", at + 1)),
            Row::Scope { reference, .. } => self.asks_for(DebugViewAction::ToggleValue(*reference)),
            Row::Variable { value, .. } if value.reference > 0 => self.asks_for(DebugViewAction::ToggleValue(value.reference)),
            Row::NewWatch => self.type_into(&row, StopField::Condition),
            Row::Thread(id) => self.asks_for(DebugViewAction::SelectThread(*id)),
            Row::Frame(at) => self.asks_for(DebugViewAction::SelectFrame(*at)),
            Row::Stop { path, line, .. } if is_switch => {
                self.asks_for(DebugViewAction::ToggleBreakpointEnabled { path: path.clone(), line: *line });
            }
            Row::Stop { path, shown, .. } => {
                self.asks_for(DebugViewAction::OpenLocation { path: path.clone(), line: *shown as usize, column: 0 });
            }
            Row::Watched { id } if is_switch => self.asks_for(DebugViewAction::IgnoreChanges(id.clone())),
            Row::Filter { id, is_on } => self.asks_for(DebugViewAction::SetExceptionFilter { id: id.clone(), on: !is_on }),
            _ => {}
        }
    }

    fn tool_pressed(&mut self, at: usize, which: usize) {
        let (Some(row), Some(&tool)) = (self.row(at).cloned(), self.lines.tools.get(at).and_then(|tools| tools.get(which))) else {
            return;
        };
        match (tool, &row) {
            (Tool::AddWatch | Tool::Edit, _) => self.type_into(&row, StopField::Condition),
            (Tool::Remove, _) => self.remove(&row),
            (Tool::StopAtChanges, _) => self.stop_at_changes(&row),
            (Tool::AllOn, _) => self.asks_for(DebugViewAction::EnableAllBreakpoints),
            (Tool::AllOff, _) => self.asks_for(DebugViewAction::DisableAllBreakpoints),
            (Tool::RemoveAll, _) => self.asks_for(DebugViewAction::RemoveAllBreakpoints),
        }
    }

    fn stop_at_changes(&mut self, row: &Row) {
        if let Row::Variable { holder, value, .. } = row {
            self.asks_for(DebugViewAction::StopAtChanges { reference: *holder, name: value.name.clone() });
        }
    }

    /// What can be copied of a line.
    fn said(row: &Row) -> Option<String> {
        match row {
            Row::Variable { value, .. } => Some(value.value.clone()),
            Row::Watch { value, .. } => Some(value.clone()),
            _ => None,
        }
    }

    /// The name of a value whose history can be asked for.
    fn traced(row: &Row) -> Option<String> {
        match row {
            Row::Variable { value, .. } => Some(value.name.clone()),
            Row::Change { name } => Some(name.clone()),
            _ => None,
        }
    }

    /// The path and the line of a breakpoint, to switch it on or off.
    fn switch(&mut self, row: &Row) {
        if let Row::Stop { path, line, .. } = row {
            self.asks_for(DebugViewAction::ToggleBreakpointEnabled { path: path.clone(), line: *line });
        }
    }

    fn entries_of(&self, row: &Row, menu: &mut Menu) {
        match row {
            Row::Variable { value, .. } => {
                menu.add("Set Value...", "edit", "F2", Does::Edit);
                menu.add("Copy Value", "copy", "Ctrl+C", Does::Copy);
                menu.add("Watch", "add", "", Does::Watch);
                if self.seen.is_hidl {
                    menu.add("Break When Value Changes", "debug-breakpoint-data", "", Does::StopAtChanges);
                    menu.entries.add_separator();
                    menu.add(&format!("Why Is {} This Value?", value.name), "question", "", Does::Why);
                    menu.add("Pin Graph", "pinned", "", Does::Pin);
                }
            }
            Row::Change { .. } if self.seen.is_hidl => {
                menu.add("Why Did It Change?", "question", "", Does::Why);
                menu.add("Pin Graph", "pinned", "", Does::Pin);
            }
            Row::Watch { .. } => {
                menu.add("Edit...", "edit", "F2", Does::Edit);
                menu.add("Copy Value", "copy", "Ctrl+C", Does::Copy);
                menu.add("Remove", "close", "Delete", Does::Remove);
                menu.add("Remove All", "", "", Does::RemoveWatches);
            }
            Row::Frame(_) => menu.add("Copy Call Stack", "copy", "", Does::CopyStack),
            Row::Stop { is_on, .. } => {
                menu.add(if *is_on { "Disable" } else { "Enable" }, "", "", Does::Switch);
                for field in StopField::ALL {
                    menu.add(field.entry(), "", "", Does::Type(field));
                }
                menu.add("Remove", "close", "Delete", Does::Remove);
                menu.entries.add_separator();
                menu.add("Enable All", "", "", Does::AllOn);
                menu.add("Disable All", "", "", Does::AllOff);
                menu.add("Remove All", "", "", Does::RemoveStops);
            }
            Row::Watched { .. } => menu.add("Remove", "close", "Delete", Does::Remove),
            _ => {}
        }
    }
}

fn toggle<T: std::hash::Hash + Eq>(set: &mut std::collections::HashSet<T>, what: T) {
    if !set.remove(&what) {
        set.insert(what);
    }
}

/// What an entry of a menu does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Does {
    Edit,
    Copy,
    Watch,
    StopAtChanges,
    Why,
    Pin,
    Remove,
    RemoveWatches,
    CopyStack,
    Switch,
    /// Lets somebody type one of the texts of a breakpoint.
    Type(StopField),
    AllOn,
    AllOff,
    RemoveStops,
    Hex,
}

/// The entries for a line. They know it by its id, as the program may stop somewhere else while the menu is open.
struct Menu {
    entries: MenuEntries<(Does, Option<u64>)>,
    of: Option<u64>,
}

impl Menu {
    fn add(&mut self, label: &str, icon: &str, keys: &str, does: Does) {
        let entry = self.entries.add(label, (does, self.of));
        (entry.icon, entry.shortcut) = (icon.to_owned(), keys_shown(keys));
    }
}

impl ViewModel for Debugger {
    type Pick = (Does, Option<u64>);

    fn build(&self, parts: &mut Parts) {
        let (says, tone) = self.seen.says().map_or(("Run and Debug", None), |(says, tone)| (says, Some(tone)));
        let position = self.seen.position.iter().map(Button::words).collect();
        parts.head_in(HEAD, says, tone, position);
        if let Some(said) = self.seen.fault() {
            parts.message(FAULT, said, MOST_LINES);
        }
        let offers = self.offers();
        if !offers.is_empty() {
            parts.buttons(OFFERS, offers.iter().map(|offer| offer.button()).collect());
        }
        parts.list(LIST, Rows::new(Rc::clone(&self.lines) as Rc<_>).chosen(self.chosen).heads_apart());
    }

    fn heard(&mut self, part: &'static str, said: Said, _ctx: &mut EventCtx) {
        match (part, said) {
            (OFFERS, Said::Pressed(id)) => {
                if let Some(offer) = Offer::ALL.into_iter().find(|offer| offer.id() == id) {
                    self.offer(offer);
                }
            }
            (LIST, Said::Chose(at)) => self.chosen = at,
            (LIST, Said::Took(at, _)) => self.pressed(at, false),
            (LIST, Said::Switched(at)) => self.pressed(at, true),
            (LIST, Said::Tool(at, which)) => self.tool_pressed(at, which),
            (LIST, Said::Wrote(at, said)) => self.wrote(at, said),
            (LIST, Said::GaveUp) => self.typing_ended(),
            _ => {}
        }
    }

    fn asks(&mut self) -> &mut Asks {
        &mut self.asks
    }

    /// The keys for the chosen line.
    fn key(&mut self, spot: Spot, key: Key, mods: Modifiers, ctx: &mut EventCtx) -> bool {
        let Some(row) = self.chosen.and_then(|at| self.row(at)).filter(|_| matches!(spot, Spot::List(_))).cloned() else {
            return false;
        };
        match key {
            Key::F2 => self.type_into(&row, StopField::Condition),
            Key::Delete => self.remove(&row),
            Key::C if mods.primary() => match Self::said(&row) {
                Some(said) => ctx.copy_text(said),
                None => return false,
            },
            _ => return false,
        }
        true
    }

    fn menu(&self, part: &'static str, at: Option<usize>) -> MenuEntries<Self::Pick> {
        let row = at.filter(|_| part == LIST).and_then(|at| self.row(at));
        let mut menu = Menu { entries: MenuEntries::new(), of: row.and_then(Row::id) };
        if let Some(row) = row {
            self.entries_of(row, &mut menu);
        }
        if self.seen.is_stopped() {
            menu.entries.add_separator();
            menu.add(if self.seen.is_hex { "Show Decimal Values" } else { "Show Hexadecimal Values" }, "", "", Does::Hex);
        }
        menu.entries
    }

    fn picked(&mut self, (does, of): Self::Pick, ctx: &mut EventCtx) {
        match does {
            Does::CopyStack => return self.asks_for(DebugViewAction::CopyCallStack),
            Does::Hex => return self.asks_for(DebugViewAction::ToggleHexLocals),
            Does::AllOn => return self.asks_for(DebugViewAction::EnableAllBreakpoints),
            Does::AllOff => return self.asks_for(DebugViewAction::DisableAllBreakpoints),
            Does::RemoveStops => return self.asks_for(DebugViewAction::RemoveAllBreakpoints),
            Does::RemoveWatches => return self.asks_for(DebugViewAction::ClearWatches),
            _ => {}
        }
        let Some(row) = of.and_then(|id| self.row(self.lines.place_of(id)?)).cloned() else {
            return;
        };
        match does {
            Does::Edit => self.type_into(&row, StopField::Condition),
            Does::Type(field) => self.type_into(&row, field),
            Does::Copy => {
                if let Some(said) = Self::said(&row) {
                    ctx.copy_text(said);
                }
            }
            Does::Watch => self.view_actions.extend(Self::traced(&row).map(DebugViewAction::AddWatch)),
            Does::Why => self.view_actions.extend(Self::traced(&row).map(DebugViewAction::AskWhy)),
            Does::Pin => self.view_actions.extend(Self::traced(&row).map(DebugViewAction::PinValue)),
            Does::StopAtChanges => self.stop_at_changes(&row),
            Does::Remove => self.remove(&row),
            Does::Switch => self.switch(&row),
            _ => {}
        }
    }
}
