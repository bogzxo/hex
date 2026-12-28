use std::path::PathBuf;

use glam::Vec2;
use horizon_core::Rect;
use horizon_graphics::Canvas;
use horizon_input::{InputEvent, InputState, MouseButton, Phase, Pointer};
use horizon_ui::lists::{LineList, ListLine};
use horizon_ui::theme::Tone;
use horizon_ui::{Ui, Widget, WidgetId};

use super::*;
use crate::tools::debug::{
    BreakpointSpec, DapFrame, DapScope, DapState, DapThread, DapVariable, UNCAUGHT, ValueChange, WatchEntry,
};

const BOUNDS: Rect = Rect::new(0.0, 0.0, 340.0, 900.0);

fn list_of(panel: &DebugPanel) -> &LineList {
    panel.list(LIST).expect("the list")
}

fn lines_of(panel: &DebugPanel) -> Vec<Rc<ListLine>> {
    let list = list_of(panel);
    (0..list.count()).map(|at| list.line(at)).collect()
}

struct Shown {
    ui: Ui,
    id: WidgetId,
    input: InputState,
    at: f64,
}

impl Shown {
    fn new(seen: Seen) -> Self {
        let mut ui = Ui::new();
        let mut panel = DebugPanel::new();
        panel.take(seen);
        let id = ui.add(panel);
        ui.style_mut(id).unwrap().size = BOUNDS.size();
        ui.set_focus(Some(id));
        let mut shown = Self { ui, id, input: InputState::default(), at: 0.0 };
        shown.frame();
        shown
    }

    fn frame(&mut self) {
        self.ui.update(&self.input, BOUNDS, 1.0 / 60.0);
        self.input.end_frame();
        self.ui.draw(&mut Canvas::new(), 1.0);
    }

    fn panel(&mut self) -> &mut DebugPanel {
        self.ui.get_mut::<DebugPanel>(self.id).unwrap()
    }

    /// What comes of an event.
    fn after(&mut self, event: InputEvent) -> Vec<DebugViewAction> {
        // Far enough from the last one to be no double click.
        self.at += 1.0;
        self.input.push_at(self.at, event);
        self.frame();
        self.panel().drain_actions()
    }

    fn press(&mut self, at: Vec2) -> Vec<DebugViewAction> {
        self.after(InputEvent::moved(at));
        // A line does what it does as it goes down, a button when it is let go.
        let mut done = self.after(InputEvent::Pointer(Pointer::mouse(Phase::Down, at, MouseButton::Left)));
        done.extend(self.after(InputEvent::Pointer(Pointer::mouse(Phase::Up, at, MouseButton::Left))));
        done
    }

    fn key(&mut self, key: Key) -> Vec<DebugViewAction> {
        let done = self.after(InputEvent::key(key, true));
        self.after(InputEvent::key(key, false));
        done
    }

    /// Where the line with this name is.
    fn line(&mut self, name: &str) -> Rect {
        let panel = self.panel();
        let at = lines_of(panel).iter().position(|line| line.name == name).unwrap_or_else(|| panic!("no line {name}"));
        let list = panel.place_of(BOUNDS, Spot::List(LIST)).unwrap();
        list_of(panel).place(list, at)
    }

    fn names(&mut self) -> Vec<String> {
        lines_of(self.panel()).iter().map(|line| line.name.clone()).collect()
    }

    fn is_typing(&mut self) -> bool {
        list_of(self.panel()).is_editing()
    }

    /// The names of the buttons above the list.
    fn offers(&mut self) -> Vec<String> {
        self.panel().buttons(OFFERS).iter().map(|button| button.text.clone()).collect()
    }

    fn offer(&mut self, at: usize) -> Rect {
        self.panel().button_place(BOUNDS, OFFERS, at).unwrap()
    }
}

fn frame(name: &str, file: &str, line: u32) -> DapFrame {
    DapFrame {
        id: 10,
        name: name.into(),
        file: Some(file.into()),
        line,
        column: 0,
        source: None,
        instruction_pointer_reference: None,
    }
}

fn value(name: &str, value: &str, reference: i32) -> DapVariable {
    DapVariable {
        name: name.into(),
        value: value.into(),
        type_name: None,
        reference,
        read_only: false,
        evaluate_name: None,
        memory_reference: None,
        indexed_variables: None,
        named_variables: None,
    }
}

/// A script that stands at a breakpoint, `number` being what the debugger calls the first scope of this stop.
fn stopped(number: i32) -> Seen {
    Seen {
        state: Some(DapState::Stopped),
        reason: "breakpoint".into(),
        position: Some("tick 412".into()),
        is_hidl: true,
        frames: vec![frame("fixed_tick", "scripts/PlayerController.hor", 79)],
        own: vec![true],
        scopes: vec![DapScope { name: "Locals".into(), reference: number }, DapScope { name: "Globals".into(), reference: number + 1 }],
        variables: [(number, vec![value("this", "PlayerController", number + 2), value("vy", "7.27", 0)])].into(),
        open: [number].into(),
        changed: [(number, 1)].into(),
        changes: vec![ValueChange { name: "vy".into(), before: "0".into(), now: "7.27".into(), at: (number, 1) }],
        ..Seen::default()
    }
}

#[test]
fn a_stop_shows_what_changed_the_values_and_where_it_is() {
    let mut shown = Shown::new(stopped(1));
    assert_eq!(shown.names(), [
        "Changed Since Last Break", "vy", "Variables", "this", "vy", "Globals", "Watch", "Add watch expression...",
        "Call Stack", "fixed_tick", "Breakpoints", "Press F9 to add a breakpoint at the cursor",
    ]);
    let lines = lines_of(shown.panel());
    let change = lines[1].value.as_ref().unwrap();
    assert_eq!((change.before.as_str(), change.now.as_str()), ("0", "7.27"));
    assert_eq!((lines[4].value.as_ref().unwrap().tone, lines[9].note.as_str()), (Some(Tone::Warning), "PlayerController"));
    assert_eq!(lines[9].says, [("line 80".to_owned(), Tone::Warning)]);
    assert_eq!(list_of(shown.panel()).chosen(), Some(9), "the function that is looked at");

    // A part folds, and what is behind a value is asked for.
    let head = shown.line("Variables");
    assert_eq!(shown.press(head.center()), []);
    assert!(!shown.names().contains(&"this".to_owned()));
    let head = shown.line("Variables");
    shown.press(head.center());
    let this = shown.line("this");
    assert_eq!(shown.press(this.center()), [DebugViewAction::ToggleValue(3)]);
}

/// The debugger has other numbers for the same values at each stop.
#[test]
fn what_is_chosen_and_typed_into_stays_at_the_next_stop() {
    let mut shown = Shown::new(stopped(1));
    let line = shown.line("Globals");
    shown.press(line.center());
    let at = shown.names().iter().position(|name| name == "Globals");
    assert_eq!(list_of(shown.panel()).chosen(), at);
    let mut next = stopped(11);
    next.changes.clear();
    assert!(shown.panel().take(next.clone()));
    assert!(!shown.panel().take(next), "nothing is new");
    shown.frame();
    let at = shown.names().iter().position(|name| name == "Globals");
    assert_eq!(list_of(shown.panel()).chosen(), at);

    shown.key(Key::Up);
    assert_eq!(shown.key(Key::F2), []);
    assert!(shown.is_typing());
    let mut next = stopped(21);
    next.changes.clear();
    shown.panel().take(next);
    shown.frame();
    assert!(shown.is_typing(), "it goes along with its line");
    shown.after(InputEvent::Text("3.5".into()));
    // It is set where the value is now, not where it was when somebody began.
    let set = DebugViewAction::SetVariable { reference: 21, name: "vy".into(), value: "3.5".into() };
    assert_eq!(shown.key(Key::Enter), [set]);
}

#[test]
fn an_expression_is_watched_changed_and_taken_away() {
    let mut seen = stopped(1);
    let mut shown = Shown::new(seen.clone());
    let line = shown.line("Add watch expression...");
    assert_eq!(shown.press(line.center()), []);
    shown.after(InputEvent::Text("me.speed".into()));
    assert_eq!(shown.key(Key::Enter), [DebugViewAction::AddWatch("me.speed".into())]);

    let watch = |expression: &str| WatchEntry {
        expression: expression.into(),
        value: Some("0.00".into()),
        type_name: None,
        error: None,
        variable_ref: 0,
    };
    seen.watches = vec![watch("me.speed")];
    shown.panel().take(seen);
    shown.frame();
    assert!(!shown.names().contains(&"Add watch expression...".to_owned()), "the head has an icon for more");
    let head = shown.line("Watch");
    assert_eq!(shown.press(Vec2::new(head.right() - 20.0, head.center().y)), []);
    assert!(shown.is_typing() && shown.names().contains(&"Add watch expression...".to_owned()));
    shown.key(Key::Escape);
    shown.frame();
    assert!(!shown.names().contains(&"Add watch expression...".to_owned()), "it is only there to be typed into");

    let line = shown.line("me.speed");
    shown.press(line.center());
    shown.key(Key::F2);
    shown.after(InputEvent::Text("me.height".into()));
    let changed = DebugViewAction::EditWatch { index: 0, expression: "me.height".into() };
    assert_eq!(shown.key(Key::Enter), [changed]);
    assert_eq!(shown.key(Key::Delete), [DebugViewAction::RemoveWatch(0)]);
}

fn stop(line: u32) -> BreakpointSpec {
    BreakpointSpec::new(PathBuf::from("scripts/Gate.hor"), line)
}

#[test]
fn a_breakpoint_is_switched_off_at_its_point_and_opened_at_its_name() {
    let mut spot = stop(30);
    (spot.condition, spot.hits) = (Some("vy > 7".into()), 3);
    let mut shown = Shown::new(Seen { stops: vec![spot], ..Seen::default() });
    assert_eq!(lines_of(shown.panel()).iter().find(|line| line.name == "Gate").unwrap().note, "vy > 7, hit 3 times");
    let line = shown.line("Gate");
    let path = PathBuf::from("scripts/Gate.hor");
    let switched = DebugViewAction::ToggleBreakpointEnabled { path: path.clone(), line: 30 };
    assert_eq!(shown.press(Vec2::new(line.x + 20.0, line.center().y)), [switched]);
    let opened = DebugViewAction::OpenLocation { path: path.clone(), line: 30, column: 0 };
    assert_eq!(shown.press(Vec2::new(line.x + 60.0, line.center().y)), [opened]);
    shown.key(Key::F2);
    shown.after(InputEvent::Text("vy > 8".into()));
    let changed = DebugViewAction::SetStopField { path, line: 30, field: StopField::Condition, text: "vy > 8".into() };
    assert_eq!(shown.key(Key::Enter), [changed]);
}

/// The dot is there too.
#[test]
fn a_breakpoint_is_listed_at_the_line_that_the_debugger_took() {
    let mut spot = stop(59);
    spot.bound_line = 60;
    let said = |spot: &BreakpointSpec| {
        let mut shown = Shown::new(Seen { stops: vec![spot.clone()], ..Seen::default() });
        let lines = lines_of(shown.panel());
        lines.iter().find(|line| line.name == "Gate").unwrap().says[0].0.clone()
    };
    assert_eq!(said(&spot), "line 60");
    spot.verified = true;
    assert_eq!(said(&spot), "line 61");
}

/// Gray is a breakpoint that the debugger couldn't place, in the list like in the gutter.
#[test]
fn a_breakpoint_without_an_answer_yet_is_listed_as_one_that_works() {
    let mut spot = stop(59);
    let works = |spot: &BreakpointSpec| {
        let mut shown = Shown::new(Seen { state: Some(DapState::Running), stops: vec![spot.clone()], ..Seen::default() });
        let lines = lines_of(shown.panel());
        lines.iter().find(|line| line.name == "Gate").unwrap().point == Some((Tone::Danger, true))
    };
    assert!(works(&spot));
    spot.adapter_id = Some(3);
    assert!(!works(&spot));
    spot.verified = true;
    assert!(works(&spot));
}

#[test]
fn the_panel_turns_stops_at_errors_off() {
    let mut tools = Tools::new();
    let mut panel = DebugPanel::new();
    for wanted in [true, false, true] {
        panel.sync_from_tools(&tools);
        let is_on = panel.lines.rows.iter().find_map(|row| match row {
            Row::Filter { id, is_on } if id == UNCAUGHT => Some(*is_on),
            _ => None,
        });
        assert_eq!(is_on, Some(wanted));
        let ask = vec![DebugViewAction::SetExceptionFilter { id: UNCAUGHT.into(), on: !wanted }];
        apply_debug_actions(&mut tools, ask, &mut Vec::new());
    }
}

/// A game was started by the app, so the debugger alone can't start it again.
#[test]
fn restart_and_stop_are_left_to_the_app() {
    let mut out = vec![];
    apply_debug_actions(&mut Tools::new(), vec![DebugViewAction::Restart, DebugViewAction::Stop], &mut out);
    let asked = ["debug.restart", "debug.stop"].map(|id| AppAction::RunCommand(id.to_owned()));
    assert_eq!(out, asked);
}

/// A running game takes a script when it is saved, so there is nothing to fix and resume.
#[test]
fn a_mistake_in_a_game_offers_only_what_a_game_can_do() {
    let offered = |is_game: bool, is_hidl: bool| {
        let seen = Seen { fault: Some("Division by zero".into()), is_game, is_hidl, ..stopped(1) };
        Shown::new(seen)
    };
    let mut fixes = offered(false, true);
    assert_eq!(fixes.offers(), ["Fix and Resume", "Continue with Value...", "Skip Failed Call"]);
    let first = fixes.offer(0);
    assert_eq!(fixes.press(first.center()), [DebugViewAction::FixAndResume]);
    assert_eq!(offered(true, true).offers(), ["Continue with Value...", "Skip Failed Call"]);
    assert_eq!(offered(false, false).offers(), [""; 0], "another debugger can do none of it");
}

/// The message of a fault is what somebody stopped for, so all of it is there in a narrow panel, and nothing lies over
/// anything else.
#[test]
fn the_message_of_a_fault_is_broken_into_lines() {
    let message = "Index 13 is out of bounds for a list of length 3, and the list was made in Coin.fixed_tick";
    let mut panel = DebugPanel::new();
    let above = |panel: &DebugPanel, width: f32| {
        let bounds = Rect::new(0.0, 0.0, width, 900.0);
        let buttons: Vec<Rect> = (0..3).map(|at| panel.button_place(bounds, OFFERS, at).unwrap()).collect();
        let list = panel.place_of(bounds, Spot::List(LIST)).unwrap();
        assert!(buttons.iter().all(|button| button.right() <= width && button.bottom() <= list.y), "{buttons:?} at {width}");
        buttons[0].y
    };
    // The buttons are there already, so a panel without them says how high the words are.
    panel.take(Seen { fault: Some("No".into()), ..stopped(1) });
    settle(&mut panel);
    let one = above(&panel, 2000.0);
    panel.take(Seen { fault: Some(message.into()), ..stopped(1) });
    settle(&mut panel);
    assert_eq!(panel.says(FAULT), message);
    assert_eq!(above(&panel, 2000.0), one, "one line has room there");
    let (narrow, usual) = (above(&panel, 240.0), above(&panel, 320.0));
    assert!(narrow > usual && usual > one, "{narrow}, {usual}, {one}");
    assert_eq!(panel.tooltip_at(Rect::new(0.0, 0.0, 240.0, 900.0), Vec2::new(60.0, 60.0)), None, "all of it can be read");

    // A very long one leaves room for the rest, and the tooltip has all of it.
    let long = "word ".repeat(400);
    panel.take(Seen { fault: Some(long.clone()), ..stopped(1) });
    settle(&mut panel);
    let eight = above(&panel, 240.0);
    let line = horizon_graphics::Font::ui().line_height(horizon_ui::look::text::NAME).round();
    assert_eq!(eight - one, line * (MOST_LINES - 1) as f32);
    assert_eq!(panel.tooltip_at(Rect::new(0.0, 0.0, 240.0, 900.0), Vec2::new(60.0, 60.0)), Some(long));
}

/// Shows what the panel has now, as its next frame does.
fn settle(panel: &mut DebugPanel) {
    panel.focus_entered(false);
}

/// While a game stands still nothing else asks for a frame, and what a button looks like would never be seen.
#[test]
fn the_button_under_the_pointer_is_drawn_again() {
    let mut shown = Shown::new(Seen::default());
    assert_eq!(shown.offers()[0], "Start Debugging");
    let area = shown.offer(0);
    shown.frame();
    shown.frame();
    assert!(!shown.ui.needs_redraw());
    shown.input.push(InputEvent::moved(area.center()));
    shown.ui.update(&shown.input, BOUNDS, 0.0);
    assert!(shown.ui.needs_redraw());
    shown.input.end_frame();
    shown.press(area.center());
    assert_eq!(shown.panel().app_actions, [AppAction::RunCommand("debug.continue".into())]);
}

#[test]
fn threads_and_code_from_outside_are_there_to_be_chosen() {
    let thread = |id, name: &str| DapThread { id, name: name.into() };
    let files = ["main.rs", "std.rs", "core.rs", "alloc.rs", "app.rs"];
    let mut shown = Shown::new(Seen {
        threads: vec![thread(1, "Simulation"), thread(2, "Worker #1")],
        thread: 2,
        frames: files.iter().map(|file| frame(file, &format!("src/{file}"), 1)).collect(),
        own: vec![true, false, false, false, true],
        ..stopped(1)
    });
    let names = shown.names();
    let from = |name: &str| names.iter().position(|own| own == name).unwrap();
    assert_eq!(names[from("Threads") + 1..from("Call Stack")], ["Simulation", "Worker #1"]);
    assert_eq!(names[from("Call Stack") + 1..from("Breakpoints")], ["main.rs", "External code", "app.rs"]);
    let line = shown.line("Simulation");
    assert_eq!(shown.press(line.center()), [DebugViewAction::SelectThread(1)]);
    let line = shown.line("External code");
    shown.press(line.center());
    let line = shown.line("core.rs");
    assert_eq!(shown.press(line.center()), [DebugViewAction::SelectFrame(2)]);
}

#[test]
fn what_f5_starts_is_chosen_here() {
    let start = |name: &str, is_chosen| Start { name: name.into(), says: "HIDL".into(), is_chosen };
    let mut shown = Shown::new(Seen::default());
    shown.panel().set_starts(vec![start("yard", true)]);
    assert!(!shown.names().contains(&"Launch Configuration".to_owned()), "there is nothing to choose");
    shown.panel().set_starts(vec![start("yard", true), start("tests", false)]);
    shown.frame();
    let line = shown.line("tests");
    shown.press(line.center());
    assert_eq!(shown.panel().app_actions, [AppAction::RunCommand("run.select_target:2".into())]);
}
