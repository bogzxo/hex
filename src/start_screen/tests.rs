use horizon_input::InputState;

use super::*;

const ROOM: Rect = Rect::new(0.0, 0.0, 1600.0, 1000.0);

fn command(id: &str) -> AppAction {
    AppAction::RunCommand(id.to_owned())
}

fn card(name: &str) -> Card {
    Card {
        name: name.to_owned(),
        says: "2 h ago".to_owned(),
        says_large: "Main.scene.hor is open, 2 h ago".to_owned(),
        button: "Go On",
        art: Art::Sign(Icon::FOLDER, Family::Other),
        tip: format!("C:/games/{name}"),
        does: vec![command(name)],
        recent: Some(PathBuf::from(name)),
    }
}

fn page() -> Page {
    Page {
        version: "5.0".to_owned(),
        things: vec![Line::new(Icon::FILE, "New File", command("new")), Line::new(Icon::ADD, "New Project...", command("project"))],
        steps: Some(Steps { done: 1, of: 5, next: "Run a first program".to_owned(), tip: "Three lines".to_owned(), does: command("run") }),
        more: vec![Line::new(Icon::GEAR, "Settings", command("settings"))],
        cards: ["yard", "racer", "notes", "tiles"].map(card).into(),
        all: Some(Line::new(Icon::FOLDER, "14 projects in all", command("all"))),
    }
}

/// The screen in a window of its own.
struct Shown {
    ui: Ui,
    input: InputState,
    root: WidgetId,
    room: Rect,
}

impl Shown {
    fn with(page: Page, room: Rect) -> Self {
        let mut ui = Ui::new();
        let root = ui.add(StartScreen::default());
        ui.get_mut::<StartScreen>(root).unwrap().show(page);
        let mut shown = Self { ui, input: InputState::default(), root, room };
        shown.frame();
        shown.ui.set_focus(Some(root));
        shown.frame();
        shown
    }

    fn frame(&mut self) {
        self.ui.update(&self.input, self.room, 0.02);
        self.input.end_frame();
    }

    fn key(&mut self, key: Key) {
        for down in [true, false] {
            self.input.push(InputEvent::key(key, down));
            self.frame();
        }
    }

    fn click(&mut self, at: Vec2) {
        self.input.push(InputEvent::moved(at));
        self.frame();
        for down in [true, false] {
            self.input.push(InputEvent::mouse(MouseButton::Left, down, at));
            self.frame();
        }
    }

    fn screen(&self) -> &StartScreen {
        self.ui.get::<StartScreen>(self.root).unwrap()
    }

    fn place(&self, spot: Spot) -> Rect {
        let screen = self.screen();
        let shown = screen.shown(&screen.places(self.room));
        shown.into_iter().find(|(there, _)| *there == spot).expect("it is on show").1
    }

    /// The names of the commands that were asked for.
    fn asked(&mut self) -> Vec<String> {
        let wishes = self.ui.get_mut::<StartScreen>(self.root).unwrap().take_wishes();
        let said = |wish| match wish {
            Wish::Do(does) => does.iter().map(|does| format!("{does:?}")).collect(),
            other => format!("{other:?}"),
        };
        wishes.into_iter().map(said).collect()
    }
}

#[test]
fn enter_goes_on_with_the_last_project() {
    let mut shown = Shown::with(page(), ROOM);
    shown.key(Key::Enter);
    assert_eq!(shown.asked(), [format!("{:?}", command("yard"))]);
    // Without one it begins at the top.
    let mut shown = Shown::with(Page { cards: Vec::new(), all: None, ..page() }, ROOM);
    shown.key(Key::Enter);
    assert_eq!(shown.asked(), [format!("{:?}", command("new"))]);
}

#[test]
fn the_arrow_keys_go_to_what_is_beside() {
    let mut shown = Shown::with(page(), ROOM);
    let mut walk = |keys: &[Key]| {
        keys.iter().for_each(|key| shown.key(*key));
        shown.screen().at
    };
    assert_eq!(walk(&[Key::Down]), Spot::Card(1), "the nearest below the large one");
    assert_eq!(walk(&[Key::Right, Key::Right]), Spot::Card(3));
    assert_eq!(walk(&[Key::Right]), Spot::Card(3), "nothing is beyond it");
    assert_eq!(walk(&[Key::Up]), Spot::Card(0));
    assert!(matches!(walk(&[Key::Left]), Spot::Thing(_) | Spot::Step | Spot::More(_)));
    assert_eq!(walk(&[Key::Home]), Spot::Thing(0));
    assert_eq!(walk(&[Key::Down, Key::Down, Key::Down]), Spot::More(0));
}

#[test]
fn tab_goes_through_everything_once() {
    let mut shown = Shown::with(page(), ROOM);
    shown.key(Key::Home);
    let count = shown.screen().spots().count();
    let mut seen = vec![shown.screen().at];
    for _ in 1..count {
        shown.key(Key::Tab);
        seen.push(shown.screen().at);
    }
    assert_eq!(seen, shown.screen().spots().collect::<Vec<_>>());
}

#[test]
fn a_press_does_what_stands_there() {
    let mut shown = Shown::with(page(), ROOM);
    for (spot, name) in [
        (Spot::Thing(1), "project"),
        (Spot::Step, "run"),
        (Spot::More(0), "settings"),
        (Spot::Card(2), "notes"),
        (Spot::All, "all"),
    ] {
        shown.click(shown.place(spot).center());
        assert_eq!(shown.asked(), [format!("{:?}", command(name))]);
    }
    // One that is let go elsewhere does nothing.
    let [from, to] = [Spot::Card(1), Spot::Card(2)].map(|spot| shown.place(spot).center());
    shown.input.push(InputEvent::mouse(MouseButton::Left, true, from));
    shown.frame();
    shown.input.push(InputEvent::moved(to));
    shown.input.push(InputEvent::mouse(MouseButton::Left, false, to));
    shown.frame();
    assert!(shown.asked().is_empty());
}

#[test]
fn a_card_can_be_taken_away_and_the_steps_can_be_hidden() {
    let mut shown = Shown::with(page(), ROOM);
    shown.key(Key::Down);
    shown.key(Key::Delete);
    assert_eq!(shown.asked(), [format!("{:?}", Wish::Forget("racer".into()))]);

    let menu = |shown: &Shown, spot| {
        let entries = shown.screen().context_menu_at(ROOM, shown.place(spot).center());
        entries.into_iter().map(|entry| entry.label).collect::<Vec<_>>()
    };
    assert_eq!(menu(&shown, Spot::Card(0)), ["Remove from Recent"]);
    assert_eq!(menu(&shown, Spot::Step), ["Hide First Steps"]);
    assert!(menu(&shown, Spot::Thing(0)).is_empty());

    // A thing to begin with isn't in any list.
    let first = Card { recent: None, ..card("lesson") };
    let mut shown = Shown::with(Page { cards: vec![first], ..page() }, ROOM);
    assert!(menu(&shown, Spot::Card(0)).is_empty());
    shown.key(Key::Delete);
    assert!(shown.asked().is_empty());
}

#[test]
fn a_low_window_scrolls_to_the_part_with_the_keyboard() {
    let room = Rect::new(0.0, 0.0, 760.0, 420.0);
    let mut shown = Shown::with(page(), room);
    for _ in 0..shown.screen().spots().count() {
        shown.key(Key::Tab);
        let at = shown.place(shown.screen().at);
        assert!(at.y >= -0.5 && (at.bottom() <= room.bottom() + 0.5 || at.height > room.height), "{at:?}");
    }
}

#[test]
fn it_rests_while_nobody_does_anything() {
    let mut shown = Shown::with(page(), ROOM);
    shown.click(Vec2::new(3.0, 3.0));
    let mut canvas = horizon_graphics::Canvas::new();
    shown.ui.draw(&mut canvas, 1.0);
    for _ in 0..20 {
        shown.frame();
    }
    shown.ui.draw(&mut canvas, 1.0);
    shown.frame();
    assert!(!shown.ui.needs_redraw());
}
