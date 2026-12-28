use glam::Vec2;
use horizon_core::Rect;
use horizon_graphics::Canvas;
use horizon_input::{InputEvent, InputState, Key, MouseButton};
use horizon_ui::{Ui, WidgetId};

use super::*;
use TestOutcome::{Failed, NotRun, Passed, Skipped};

const DOORS: &str = "scripts/Doors.hor";

struct Shown {
    ui: Ui,
    input: InputState,
    id: WidgetId,
    area: Rect,
}

impl Shown {
    fn new(projects: Vec<ProjectView>, running: bool) -> Self {
        let mut ui = Ui::new();
        let id = ui.add(TestExplorerPanel::new());
        let mut shown = Self { ui, input: InputState::default(), id, area: Rect::new(0.0, 0.0, 372.0, 700.0) };
        shown.frame();
        shown.ui.set_focus(Some(id));
        shown.told(projects, running);
        shown
    }

    fn told(&mut self, projects: Vec<ProjectView>, running: bool) {
        let ended = (!running).then(|| (Duration::from_millis(12_800), Instant::now()));
        let status = PanelStatus { running, discovering: false, discovered: true, ended, keys: "Ctrl+R A".to_owned() };
        self.panel().set_data(projects, status);
        self.frame();
    }

    fn panel(&mut self) -> &mut TestExplorerPanel {
        self.ui.get_mut(self.id).expect("the panel")
    }

    fn frame(&mut self) {
        self.ui.update(&self.input, self.area, 0.016);
        self.input.end_frame();
        self.ui.draw(&mut Canvas::new(), 1.0);
    }

    fn send(&mut self, event: InputEvent) {
        self.input.push(event);
        self.frame();
    }

    fn key(&mut self, key: Key) {
        self.send(InputEvent::key(key, true));
        self.send(InputEvent::key(key, false));
    }

    fn click(&mut self, at: Vec2) -> Vec<TestPanelAction> {
        for down in [true, false] {
            self.send(InputEvent::mouse(MouseButton::Left, down, at));
        }
        self.panel().drain_actions()
    }

    /// The rows as they read, one that is chosen with a star before it.
    fn reads(&mut self) -> Vec<String> {
        let list = self.panel().list(LIST).expect("the list");
        let read = |at: usize| {
            let line = list.line(at);
            let star = if list.chosen() == Some(at) { "*" } else { "" };
            let says = line.says.first().map_or("", |(says, _)| says);
            let said = [line.name.as_str(), &line.note, says];
            format!("{star}{}{}", "  ".repeat(line.depth), said.into_iter().filter(|said| !said.is_empty()).collect::<Vec<_>>().join(" | "))
        };
        (0..list.count()).map(read).collect()
    }

    fn list_place(&mut self) -> Rect {
        let area = self.area;
        self.panel().place_of(area, Spot::List(LIST)).expect("the list")
    }

    fn row(&mut self, name: &str) -> Vec2 {
        let place = self.list_place();
        let list = self.panel().list(LIST).expect("the list");
        let row = (0..list.count()).find(|row| list.line(*row).name == name).expect(name);
        list.place(place, row).center()
    }

    /// What the chosen test said, as it stands below its name, and the names of the buttons there.
    fn said(&mut self) -> (Vec<String>, Vec<String>) {
        let below = self.panel().list(LIST).expect("the list").below().expect("a reason");
        (below.texts.iter().map(|text| text.says.clone()).collect(), below.tools.iter().map(|tool| tool.text.clone()).collect())
    }

    /// Presses a button of the head.
    fn press(&mut self, which: usize) -> Vec<TestPanelAction> {
        let area = self.area;
        let button = self.panel().button_place(area, HEAD, which).expect("a button");
        self.click(button.center())
    }

    fn head(&mut self) -> Vec<String> {
        self.panel().buttons(HEAD).iter().map(|tool| tool.text.clone()).collect()
    }
}

fn test(suite: &str, name: &str, outcome: TestOutcome) -> TestView {
    let failed = outcome == Failed;
    let file = PathBuf::from(suite);
    let frame = StackFrame { text: format!("{suite}:19"), file: Some(file.clone()), line: 19 };
    TestView {
        key: format!("game {suite} {name}"),
        full_name: format!("{suite}::{name}"),
        name: name.to_owned(),
        scene: None,
        outcome,
        running: false,
        duration: (outcome != NotRun).then(|| Duration::from_millis(400)),
        ticks: None,
        message: if failed { "coins is 0, not 1".to_owned() } else { String::new() },
        frames: if failed { vec![frame] } else { Vec::new() },
        file: Some(file),
        line: 4,
        cases: Vec::new(),
    }
}

fn project(suites: &[(&str, &[(&str, TestOutcome)])]) -> ProjectView {
    let suite = |(name, tests): &(&str, &[(&str, TestOutcome)])| SuiteView {
        key: format!("game suite {name}"),
        name: (*name).to_owned(),
        tests: tests.iter().map(|(test_name, outcome)| test(name, test_name, *outcome)).collect(),
    };
    ProjectView { id: "game".to_owned(), name: "game".to_owned(), kind: TestKind::Hidl, running: false, suites: suites.iter().map(suite).collect() }
}

#[test]
fn what_failed_stands_first_with_what_it_said() {
    let one = project(&[(DOORS, &[("open", Passed), ("shut", Failed), ("lock", Skipped), ("key", NotRun)])]);
    let mut shown = Shown::new(vec![one.clone()], true);
    shown.told(vec![one], false);
    let all = ["Failed | 1", "*shut | 400 ms", "Passed | 1 in 400 ms", "open | 400 ms", "Skipped | 1", "lock | 400 ms", "Not Run | 1", "key"];
    assert_eq!(shown.reads(), all, "one file needs no row of its own");
    let (texts, buttons) = shown.said();
    assert_eq!(texts, ["coins is 0, not 1", "Doors.hor, line 19"], "the place is said once");
    assert_eq!(buttons, ["Debug", "Run Again"]);
}

#[test]
fn a_test_in_a_scene_says_how_far_the_game_came() {
    let mut one = project(&[(DOORS, &[("shut", Failed)])]);
    let test = &mut one.suites[0].tests[0];
    (test.scene, test.ticks) = (Some("scenes.Level".to_owned()), Some(384));
    let mut shown = Shown::new(vec![one.clone()], true);
    shown.told(vec![one], false);
    let (texts, buttons) = shown.said();
    assert_eq!(texts[1], "Doors.hor, line 19, after 384 ticks in scenes.Level");
    assert_eq!(buttons, ["Debug", "Run Again"]);
}

#[test]
fn a_test_goes_to_the_part_of_its_result_and_stays_chosen() {
    let with = |shut| vec![project(&[(DOORS, &[("open", Passed), ("shut", shut)])])];
    let mut shown = Shown::new(with(Failed), true);
    shown.told(with(Failed), false);
    assert_eq!(shown.reads()[1], "*shut | 400 ms");
    shown.told(with(Passed), false);
    assert_eq!(shown.reads(), ["Passed | 2 in 800 ms", "open | 400 ms", "*shut | 400 ms"]);
}

#[test]
fn files_have_a_row_only_where_there_are_several() {
    let two = project(&[(DOORS, &[("open", Passed), ("shut", Failed)]), ("scripts/ui/Bar.hor", &[("full", Passed)])]);
    let mut shown = Shown::new(vec![two], false);
    let expected = [
        "Failed | 1",
        "shut | Doors.hor | 400 ms",
        "Passed | 2 in 800 ms",
        "  Doors.hor | scripts | 1",
        "    open | 400 ms",
        "  Bar.hor | scripts/ui | 1",
        "    full | 400 ms",
    ];
    assert_eq!(shown.reads(), expected);

    // A fold holds while the results change.
    let on = shown.row("Bar.hor");
    shown.click(on);
    assert_eq!(shown.reads().len(), 6);
    shown.panel().collapse_all();
    shown.frame();
    assert_eq!(shown.reads(), ["Failed | 1", "shut | Doors.hor | 400 ms", "Passed | 2 in 800 ms"], "what failed stays open");
}

#[test]
fn the_filter_finds_a_test_in_what_is_folded() {
    let names: Vec<(String, TestOutcome)> = (0..20).map(|at| (format!("{at}_of_many"), Passed)).collect();
    let tests: Vec<(&str, TestOutcome)> = names.iter().map(|(name, outcome)| (name.as_str(), *outcome)).collect();
    let mut shown = Shown::new(vec![project(&[(DOORS, &tests), ("Bar.hor", &[("full", Passed)])])], false);
    let area = shown.area;
    assert!(shown.panel().place_of(area, Spot::Field(FILTER)).is_some(), "so many need a field");
    shown.panel().collapse_all();
    shown.panel().focus_filter();
    shown.send(InputEvent::Text("17_".to_owned()));
    assert_eq!(shown.reads(), ["Passed | 1 in 400 ms", "  Doors.hor | scripts | 1", "    17_of_many | 400 ms"]);
    shown.send(InputEvent::Text("x".to_owned()));
    assert!(shown.reads().is_empty());
    assert_eq!(shown.panel().says(NONE), "No test has that in its name.");
    shown.key(Key::Escape);
    assert_eq!(shown.panel().filter(), "");
    // Enter goes on with what was found.
    shown.send(InputEvent::Text("17_".to_owned()));
    shown.key(Key::Enter);
    shown.key(Key::Down);
    shown.key(Key::Down);
    shown.key(Key::Enter);
    let asked = shown.panel().drain_actions();
    assert!(matches!(&asked[..], [TestPanelAction::Run { what, .. }] if what == "17_of_many"), "{asked:?}");
}

#[test]
fn what_is_pressed_is_done() {
    let one = project(&[(DOORS, &[("open", Passed), ("shut", Failed)])]);
    let mut shown = Shown::new(vec![one.clone()], true);
    assert_eq!(shown.head(), ["Stop"]);
    assert_eq!(shown.press(0), [TestPanelAction::Cancel]);

    shown.told(vec![one], false);
    assert_eq!(shown.head(), ["All", "Failed"]);
    assert_eq!(shown.press(0), [TestPanelAction::RunAll]);
    assert_eq!(shown.press(1), [TestPanelAction::RunFailed]);

    let place = shown.list_place();
    let button = |shown: &mut Shown, id: &str| shown.panel().list(LIST).expect("the list").button_place(place, id).expect("a button").center();
    let debug = button(&mut shown, DEBUG);
    let (project, names, what) = ("game".to_owned(), Some(vec![format!("{DOORS}::shut")]), "shut".to_owned());
    let to_debug = TestPanelAction::Debug { project: project.clone(), names: names.clone(), what: what.clone() };
    assert_eq!(shown.click(debug), [to_debug]);
    let again = button(&mut shown, AGAIN);
    let run = TestPanelAction::Run { project, names, what };
    assert_eq!(shown.click(again), [run.clone()]);
    let lead = shown.panel().list(LIST).expect("the list").text_place(place, 1).expect("the place");
    assert_eq!(shown.click(Vec2::new(lead.x + 4.0, lead.center().y)), [TestPanelAction::Open { path: DOORS.into(), line: 19 }]);
    shown.key(Key::Enter);
    assert_eq!(shown.panel().drain_actions(), [run]);

    let open = shown.row("open");
    assert_eq!(shown.click(open), [TestPanelAction::Open { path: DOORS.into(), line: 4 }]);
    assert_eq!(shown.reads().iter().find(|row| row.starts_with('*')).map(String::as_str), Some("*open | 400 ms"));
}

#[test]
fn everything_about_a_failure_is_done_with_the_keys() {
    let one = project(&[(DOORS, &[("shut", Failed)])]);
    let mut shown = Shown::new(vec![one.clone()], true);
    shown.told(vec![one], false);
    shown.key(Key::Right);
    shown.key(Key::Enter);
    assert_eq!(shown.panel().drain_actions(), [TestPanelAction::Open { path: DOORS.into(), line: 19 }]);
    shown.key(Key::Right);
    shown.key(Key::Enter);
    let debug = TestPanelAction::Debug { project: "game".to_owned(), names: Some(vec![format!("{DOORS}::shut")]), what: "shut".to_owned() };
    assert_eq!(shown.panel().drain_actions(), [debug]);
}

#[test]
fn what_somebody_reads_stays_when_tests_come_in_above() {
    let names: Vec<String> = (0..60).map(|at| format!("{at}")).collect();
    let with = |failed: usize| {
        let tests: Vec<_> = names.iter().enumerate().map(|(at, name)| (name.as_str(), if at < failed { Failed } else { Passed })).collect();
        vec![project(&[(DOORS, &tests)])]
    };
    let mut shown = Shown::new(with(0), true);
    // From the field for the filter, which is there with so many, into the list.
    shown.key(Key::Down);
    shown.key(Key::End);
    while !shown.reads().iter().any(|row| row.strip_prefix('*').is_some_and(|row| row.trim_start().starts_with("50"))) {
        assert!(shown.panel().list(LIST).expect("the list").chosen() > Some(0), "{:?}", shown.reads());
        shown.key(Key::Up);
    }
    let before = shown.row("50");
    assert!(shown.list_place().contains(before), "{before}");
    shown.told(with(5), true);
    assert_eq!(shown.row("50"), before);
}

#[test]
fn an_empty_list_names_every_language_that_tests_are_found_of() {
    let mut shown = Shown::new(Vec::new(), false);
    let said = shown.panel().says(NONE).to_owned();
    assert!(said.starts_with("No tests were found. Hex looks for test \"...\" in HIDL, test_* in Python, #[test] in Rust,"), "{said}");
    assert!(said.ends_with(" and unittest in D."), "{said}");
    for kind in TestKind::all() {
        assert!(said.contains(kind.label()) && said.contains(kind.mark()), "{kind:?}");
    }
    assert!(shown.panel().buttons(HEAD)[0].is_off, "there is nothing to run");
}

#[test]
fn nothing_lies_over_anything_else() {
    let many: Vec<(&str, TestOutcome)> = vec![("a_name_that_is_much_longer_than_any_panel_is_wide", Failed); 14];
    for (projects, running) in [
        (Vec::new(), false),
        (vec![project(&[(DOORS, &many)])], false),
        (vec![project(&[(DOORS, &many)])], true),
        (vec![project(&[(DOORS, &[("key", NotRun)])])], false),
    ] {
        for wide in [220.0, 372.0, 700.0] {
            let mut shown = Shown::new(projects.clone(), true);
            shown.told(projects.clone(), running);
            shown.area = Rect::new(0.0, 0.0, wide, 500.0);
            shown.frame();
            let area = shown.area;
            let place = shown.list_place();
            let panel = shown.panel();
            let spots = [Spot::Bar(HEAD), Spot::Own(COUNTS), Spot::Field(FILTER), Spot::List(LIST)];
            let parts: Vec<Rect> = spots.into_iter().filter_map(|spot| panel.place_of(area, spot)).filter(|area| area.height > 0.0).collect();
            for (at, area) in parts.iter().enumerate() {
                assert!(area.x >= 0.0 && area.right() <= wide && area.bottom() <= 500.0, "{area:?} at {wide}");
                for other in &parts[at + 1..] {
                    assert!(area.bottom() <= other.y + 0.01, "{area:?} and {other:?} at {wide}");
                }
            }
            let list = panel.list(LIST).expect("the list");
            if let Some(below) = list.below() {
                let last = list.text_place(place, below.texts.len() - 1).expect("the last text");
                for tool in &below.tools {
                    let button = list.button_place(place, &tool.id).expect("a button");
                    assert!(button.right() <= wide && last.bottom() <= button.y, "{button:?} below {last:?} at {wide}");
                }
            }
        }
    }
}
