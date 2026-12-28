//! The Engine workspace in a window of its own, beside the one with the code.
//!
//! No window of the system is opened here: the test draws both, each with an engine of its own, as the program does it.

use std::cell::RefMut;
use std::fs;
use std::path::PathBuf;

use horizon::GameEngine;
use horizon::secondary::SecondaryWindowRequest;
use horizon_input::Key;
use horizon_ui::accessibility::Role;
use horizon_ui::commands::KeyStroke;
use horizon_ui::menus::MenuBar;

use super::args::LaunchOptions;
use super::engine_mode::window::{CodeWindow, workspace, workspace_mut};
use super::shortcut_tests::press;
use super::typing_tests::Window;
use crate::HexApp;
use crate::bridge::AppAction;
use crate::settings::WindowBounds;

const OUT: KeyStroke = KeyStroke::new(Key::F11, true, false, false);
const SAVE: KeyStroke = KeyStroke::new(Key::S, true, false, false);
const SEARCH: KeyStroke = KeyStroke::new(Key::P, true, false, false);
const PALETTE: KeyStroke = KeyStroke::new(Key::P, true, true, false);
const UNDO: KeyStroke = KeyStroke::new(Key::Z, true, false, false);
const TEXT: &str = "// A script\nbehaviour Turn() {\n}\n";

fn a_scene(x: u32) -> String {
    format!("scene 3d\nentity A {{\n    position: ({x}, 0, 0),\n}}\n")
}

/// Hex with its two windows.
pub(super) struct Both {
    pub(super) code: Window,
    pub(super) engine: Option<Window>,
    asked: Option<SecondaryWindowRequest>,
    folder: PathBuf,
}

impl Both {
    /// A project with a scene and a script that is open.
    fn new(name: &str) -> Self {
        let folder = std::env::temp_dir().join(format!("hex-two-windows-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        let project = folder.join("project");
        fs::create_dir_all(&project).expect("a temporary folder");
        fs::write(project.join("Main.scene.hor"), a_scene(1)).expect("a scene");
        fs::write(project.join("Turn.hor"), TEXT).expect("a script");
        let mut both = Self::start(folder.clone());
        both.app().open_folder(project.clone());
        both.app().open_file_at(project.join("Turn.hor"), None, None);
        both.frames(3);
        both.code.click(800.0, 300.0);
        both
    }

    /// Hex starts with what is kept in this folder.
    fn start(folder: PathBuf) -> Self {
        let mut app = HexApp::new(LaunchOptions::default());
        app.test_data_dir = Some(folder.join("data"));
        Self::with(app, folder)
    }

    pub(super) fn with(app: HexApp, folder: PathBuf) -> Self {
        let mut code = Window(GameEngine::new(Default::default()));
        code.0.set_scene(CodeWindow::by_hand(app));
        let mut both = Self { code, engine: None, asked: None, folder };
        both.frames(3);
        both
    }

    fn window(&mut self) -> &mut CodeWindow {
        self.code.0.top_scene_mut::<CodeWindow>().expect("the window with the code")
    }

    pub(super) fn app(&mut self) -> RefMut<'_, HexApp> {
        self.window().app()
    }

    /// Frames until something is so, or for ten seconds. What is saved is written beside the frames, so a disk may take its time.
    fn until(&mut self, is_so: impl Fn(&Self) -> bool) {
        let end = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !is_so(self) && std::time::Instant::now() < end {
            self.frames(1);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    /// So many frames of both windows, which open and close as Hex asks for it.
    pub(super) fn frames(&mut self, count: usize) {
        for _ in 0..count {
            self.code.frame();
            if let Some((request, scene)) = self.window().take_wanted() {
                assert!(self.engine.is_none(), "a second window for the Engine");
                let mut window = Window(GameEngine::new(Default::default()));
                window.0.set_scene(scene);
                (self.engine, self.asked) = (Some(window), Some(request));
            }
            if let Some(engine) = &mut self.engine {
                engine.frame();
            }
            if self.app().engine_window_closes() {
                self.engine = None;
            }
        }
    }

    pub(super) fn run(&mut self, command: &str) {
        self.app().dispatch(AppAction::RunCommand(command.to_owned()));
        self.frames(3);
    }

    pub(super) fn engine(&mut self) -> &mut Window {
        self.engine.as_mut().expect("the window with the Engine")
    }

    fn move_to(&mut self, x: u32) {
        let scene = self.folder.join("project/Main.scene.hor");
        let mut app = self.app();
        workspace_mut!(app).expect("the workspace").move_first(&scene, &format!("({x}, 0, 0)"));
    }

    /// The unsaved texts of all scenes.
    fn unsaved(&mut self) -> Vec<String> {
        let app = self.app();
        workspace!(app).expect("the workspace").unsaved_texts().map(|(_, _, text)| text.into_owned()).collect()
    }

    fn scene_on_disk(&self) -> String {
        fs::read_to_string(self.folder.join("project/Main.scene.hor")).expect("the scene")
    }

    pub(super) fn code_text(&mut self) -> String {
        self.app().with_mounted_editor(|editor| editor.document().text()).expect("an editor")
    }

    fn end(self) {
        let folder = self.folder.clone();
        drop(self);
        let _ = fs::remove_dir_all(folder);
    }
}

#[test]
fn twenty_times_out_and_back_loses_nothing() {
    let mut both = Both::new("twenty");
    both.run("engine.enter");
    both.move_to(2);
    both.frames(2);
    let unsaved = both.unsaved();
    assert!(unsaved.len() == 1 && unsaved[0].contains("(2, 0, 0)"), "{unsaved:?}");
    let widgets = both.app().ui.roots().len();
    for round in 0..20 {
        both.run("engine.pop_out");
        assert!(both.engine.is_some(), "round {round}");
        assert!(!both.app().engine_active(), "round {round}: the code is on show");
        assert_eq!(both.unsaved(), unsaved, "round {round}");
        if round % 2 == 0 {
            both.run("engine.pop_out");
            assert!(both.app().engine_active(), "round {round}: Dock shows the workspace in the first window");
        } else {
            // The window itself is closed, which is no question and stops nothing.
            both.engine = None;
            both.frames(2);
            assert!(!both.app().engine_active(), "round {round}: the code stays on show");
        }
        assert!(both.engine.is_none() && both.app().engine_state.out.is_none(), "round {round}");
        assert_eq!(both.unsaved(), unsaved, "round {round}");
    }
    assert_eq!(both.app().ui.roots().len(), widgets, "nothing is left in the first window of any round");
    assert_eq!(both.code_text(), TEXT);

    // The history of the scene is the one of before.
    both.run("engine.pop_out");
    press(both.engine(), UNDO);
    both.frames(3);
    assert!(both.unsaved().is_empty(), "undone to what is on the disk");
    both.end();
}

#[test]
fn a_key_belongs_to_the_window_it_is_pressed_in() {
    let mut both = Both::new("keys");
    press(&mut both.code, OUT);
    both.frames(3);
    assert!(both.engine.is_some(), "Ctrl+F11 in the window with the code");
    both.move_to(2);
    both.code.types("x");
    let changed = both.code_text();
    assert_ne!(changed, TEXT);

    // Undo in the Engine takes back the scene and leaves the text alone.
    press(both.engine(), UNDO);
    both.frames(2);
    assert!(both.unsaved().is_empty());
    assert_eq!(both.code_text(), changed);

    // The same with saving, in both directions.
    both.move_to(3);
    press(both.engine(), SAVE);
    both.until(|both| both.scene_on_disk().contains("(3, 0, 0)"));
    assert!(both.scene_on_disk().contains("(3, 0, 0)"), "{}", both.scene_on_disk());
    let script = both.folder.join("project/Turn.hor");
    assert_eq!(fs::read_to_string(&script).expect("the script"), TEXT, "the script isn't saved from there");
    both.move_to(4);
    press(&mut both.code, SAVE);
    both.until(|both| fs::read_to_string(both.folder.join("project/Turn.hor")).is_ok_and(|text| text == changed));
    assert_eq!(fs::read_to_string(&script).expect("the script"), changed);
    assert!(both.scene_on_disk().contains("(3, 0, 0)"), "the scene isn't saved from there");

    // What closes a tab or changes the text does nothing from the window without them.
    let tabs = both.app().editor.tabs().len();
    press(both.engine(), KeyStroke::new(Key::W, true, false, false));
    both.frames(2);
    assert_eq!(both.app().editor.tabs().len(), tabs);

    press(both.engine(), OUT);
    both.frames(3);
    assert!(both.engine.is_none() && both.app().engine_active(), "Ctrl+F11 in the window with the Engine");
    both.end();
}

/// Where a button of the title bar is, as a screen reader finds it.
fn button(both: &mut Both, name: &str) -> (f32, f32) {
    let app = both.app();
    let tree = app.engine_state.out.as_ref().expect("the window with the Engine").ui.access_tree();
    let found = tree.iter().find_map(|node| node.find(Role::Button, name)).unwrap_or_else(|| panic!("no button {name}"));
    (found.bounds.center().x, found.bounds.center().y)
}

#[test]
fn the_title_bar_of_the_engine_searches_and_leads_back() {
    let mut both = Both::new("title-bar");
    both.run("engine.pop_out");
    let (x, y) = button(&mut both, "Search project");
    let bar = both.app().engine_state.out.as_ref().expect("the window").ui.access_tree();
    let keys = bar.iter().find_map(|node| node.find(Role::Button, "Search project")).map(|search| search.keys.clone());
    assert_eq!(keys, Some(crate::settings::keys_shown("Ctrl+P")));
    both.engine().click(x, y);
    both.frames(2);
    assert!(both.app().engine_state.out.as_ref().is_some_and(|out| out.has_picker), "the search opens where it was asked for");
    press(both.engine(), KeyStroke::new(Key::Escape, false, false, false));
    both.frames(2);

    let (x, y) = button(&mut both, "Dock Back into Hex");
    both.engine().click(x, y);
    both.frames(3);
    assert!(both.engine.is_none() && both.app().engine_active(), "the workspace is in the first window again");
    both.end();
}

/// Whether a row of a menu can be picked in the window with the Engine, and else why not.
fn row(both: &mut Both, menu: &str, label: &str) -> Result<(), String> {
    let app = both.app();
    let out = app.engine_state.out.as_ref().expect("the window with the Engine");
    let bar = out.ui.get::<MenuBar>(out.menus.widget_id().expect("mounted")).expect("the bar");
    let menu = bar.menus().iter().find(|open| open.title == menu).expect("the menu");
    let row = menu.items.iter().find(|item| item.label == label).unwrap_or_else(|| panic!("no {label}"));
    if row.enabled { Ok(()) } else { Err(row.why.clone()) }
}

#[test]
fn the_menus_of_the_engine_are_about_its_scene() {
    const EDIT: KeyStroke = KeyStroke { key: Key::E, control: false, shift: false, alt: true, raw_control: false };
    const ESCAPE: KeyStroke = KeyStroke::new(Key::Escape, false, false, false);
    let mut both = Both::new("menus");
    both.run("engine.pop_out");
    both.code.types("x");
    let changed = both.code_text();
    assert_ne!(changed, TEXT);

    // The text has a step back, and the scene has none.
    press(both.engine(), EDIT);
    both.frames(1);
    assert_eq!(row(&mut both, "Edit", "Undo"), Err("nothing to undo".to_owned()));
    assert_eq!(row(&mut both, "Edit", "Format Document"), Err("in Code only".to_owned()));
    assert_eq!(row(&mut both, "File", "Save"), Ok(()));
    press(both.engine(), ESCAPE);
    both.frames(1);

    both.move_to(2);
    both.frames(1);
    press(both.engine(), EDIT);
    both.frames(1);
    assert_eq!(row(&mut both, "Edit", "Undo"), Ok(()));
    press(both.engine(), KeyStroke::new(Key::U, false, false, false));
    both.frames(3);
    assert!(both.unsaved().is_empty(), "the scene is what is on the disk again");
    assert_eq!(both.code_text(), changed);

    // In the window with the code they are about the text.
    let state = both.app().shell_menu_state();
    assert!(state.scene.is_none() && state.file.can_undo);
    both.end();
}

#[test]
fn a_list_to_choose_from_opens_in_the_window_that_asks() {
    let mut both = Both::new("lists");
    fs::write(both.folder.join("project/Other.hor"), "// Another\n").expect("a file");
    both.app().nav_invalidate_index();
    both.run("engine.pop_out");

    press(both.engine(), SEARCH);
    let in_the_engine = |both: &mut Both| both.app().engine_state.out.as_ref().is_some_and(|out| out.has_picker);
    assert!(in_the_engine(&mut both));
    assert!(!both.app().nav_picker_open(), "the window with the code has none");
    // There somebody can go on typing.
    both.code.types("y");
    assert!(both.code_text().contains('y'));

    both.engine().types("other");
    let end = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while both.app().nav_list_due() {
        assert!(std::time::Instant::now() < end, "the files aren't found");
        both.frames(1);
    }
    assert_eq!(both.app().nav_picker_query().as_deref(), Some("other"));
    both.engine().key(Key::Enter, None);
    both.frames(4);
    let open = both.app().editor.active_path().and_then(|path| Some(path.file_name()?.to_owned()));
    let said = both.app().shell_said();
    assert_eq!(open.as_deref(), Some("Other.hor".as_ref()), "a script opens in the window with the code; Hex says {said}");
    assert!(both.engine.is_some(), "and the other window stays");

    // The palette of the one closes for the palette of the other.
    press(both.engine(), PALETTE);
    assert!(in_the_engine(&mut both) && !both.app().nav_picker_open());
    press(&mut both.code, PALETTE);
    assert!(!in_the_engine(&mut both) && both.app().nav_picker_open());
    press(&mut both.code, PALETTE);
    assert!(!both.app().nav_picker_open());

    // A window that closes with an open list takes it along, and the next one opens as ever.
    press(both.engine(), SEARCH);
    both.engine = None;
    both.frames(2);
    press(&mut both.code, SEARCH);
    assert!(both.app().nav_picker_open());
    both.end();
}

#[test]
fn the_project_remembers_its_window() {
    let mut both = Both::new("remembers");
    both.run("engine.pop_out");
    let place = WindowBounds { x: -3800.0, y: 40.0, width: 1600.0, height: 900.0, maximized: true };
    both.app().session_keep_engine_window(true, place);
    // The first window closes first: Hex ends, and with it the other one.
    assert!(both.code.0.close_requested());
    let folder = both.folder.clone();
    drop(both);

    let mut again = Both::start(folder);
    again.frames(5);
    let asked = again.asked.as_ref().expect("the workspace is out again");
    let bounds = asked.bounds.expect("a place");
    assert_eq!((bounds.x, bounds.y, bounds.width, bounds.height, bounds.maximized), (-3800, 40, 1600, 900, true));
    assert!(!asked.takes_keyboard, "somebody who starts Hex types into the code");
    assert!(!again.app().engine_active());

    // Docked, it stays in at the next start.
    again.run("engine.pop_out");
    assert!(again.engine.is_none());
    assert!(again.code.0.close_requested());
    let folder = again.folder.clone();
    drop(again);
    let mut last = Both::start(folder);
    last.frames(5);
    assert!(last.engine.is_none(), "a docked workspace comes up in its own window");
    last.end();
}

#[test]
fn the_dialog_that_publishes_goes_along() {
    let mut both = Both::new("publish");
    both.run("engine.enter");
    both.run("engine.publish_game");
    let is_open = |both: &mut Both| {
        let app = both.app();
        let window = app.engine_state.publish_window().expect("the dialog");
        let ui = app.engine_state.out.as_ref().map_or(&app.ui, |out| &out.ui);
        ui.get::<horizon_ui::FloatingWindow>(window.frame).is_some_and(horizon_ui::FloatingWindow::is_open)
    };
    assert!(is_open(&mut both));
    both.run("engine.pop_out");
    assert!(is_open(&mut both), "in the window of the Engine");
    both.run("engine.pop_out");
    assert!(is_open(&mut both), "and back");
    both.end();
}

#[test]
fn hex_with_one_window_says_so() {
    let (mut window, folder) = super::shortcut_tests::with_a_file("one-window");
    let app = super::shortcut_tests::app(&mut window);
    app.dispatch(AppAction::RunCommand("engine.pop_out".to_owned()));
    assert_eq!(app.status.message, "There is only one window here.");
    drop(window);
    let _ = fs::remove_dir_all(folder);
}
