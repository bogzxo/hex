//! The window without a screen. The test is the thread that installs, so nothing is ever written anywhere.

use std::collections::BTreeMap;
use std::sync::mpsc::{Receiver, Sender};

use hexrs_setup::install::{Done, Offer};
use hexrs_setup::list::{Entry, List, Module, Notes, Pack};
use hexrs_setup::names::{Digest, Name};
use hexrs_setup::order::{Listed, Order, Outcome, What};
use hexrs_setup::overview::{Installed, Overview};
use hexrs_setup::remove::Left;
use hexrs_setup::state::{Kind as Folder, Options};
use horizon::core::Rect;
use horizon::input::{InputEvent, Key, MouseButton};
use horizon::prelude::GameEngine;
use horizon::ui::controls::Label;

use crate::act::{Act, Kit, Tab};
use crate::page::{FOOT, FootNote, Slot};
use crate::row::{Mark, Row, Shares};
use crate::window::{Bell, Setup, View};
use crate::worker::{Help, Job, Say, Trouble, Worker};

const MEGA: u64 = 1_000_000;

fn list(version: &str) -> List {
    let modules = [
        ("hexrs", "Hex", "Editor, Git, debugger, terminals and agents", 32, 137, vec![]),
        ("hidl", "HIDL", "Completion, diagnostics, formatting and tests for .hor files, and the hidl command", 10, 32, vec![]),
        ("engine", "Engine", "Play, 3D viewport and publishing for Windows", 31, 102, vec!["hidl"]),
        ("grounds", "Terrain Textures", "Four terrain layers: grass, path, rock and forest floor", 20, 20, vec![]),
        ("browser", "Browser Publishing", "Browser target in Publish", 9, 38, vec!["engine"]),
        ("samples", "Sample Games", "Super Solstice, Rad Horizon Racer and Solstice Dungeon with source", 44, 61, vec!["engine"]),
    ];
    let digest = |id: &str| Digest::of(id.as_bytes());
    let module = |(id, name, about, _, disk, needs): &(&str, &str, &str, u64, u64, Vec<&str>)| Module {
        id: (*id).into(),
        name: (*name).into(),
        about: (*about).into(),
        needs: needs.iter().map(|need| (*need).to_owned()).collect(),
        always: *id == "hexrs",
        restart: *id == "engine",
        files: vec![Entry { name: Name::new(format!("{id}.exe")).unwrap(), size: disk * MEGA, sha256: digest(id), top: false, run: true }],
    };
    let pack = |(id, _, _, load, ..): &(&str, &str, &str, u64, u64, Vec<&str>)| Pack { address: format!("{id}.zst"), size: load * MEGA, sha256: Digest::of(format!("{id}.zst").as_bytes()), files: vec![digest(id)], from: None };
    let long = "Undo after a terrain brush stroke reverted two strokes, and the second one couldn't be restored with Redo";
    List {
        format: 1,
        program: "hexrs".into(),
        platform: "windows-x64".into(),
        serial: 7,
        version: Name::new(version).unwrap(),
        date: "2027-01-03".into(),
        notes: vec![Notes { title: "Improved".into(), lines: vec!["Scenes with 40 lights open in half the time".into(); 4] }, Notes { title: "Fixed".into(), lines: vec![long.into(); 9] }],
        starts: BTreeMap::new(),
        modules: modules.iter().map(module).collect(),
        packs: modules.iter().map(pack).collect(),
    }
}

fn listed(list: List, missing: Vec<String>, offline: bool) -> Say {
    Say::Listed(Ok(Box::new(Listed { list, missing, offline })))
}

fn release_samples(list: &mut List) {
    for (id, name, about, load) in [
        ("forest", "Forest Sample", "Streamed 3D landscape with trees, rivers and a first-person player", 44),
        ("bistro", "Bistro Sample", "Breakable Paris street and restaurant, by Amazon Lumberyard (CC BY 4.0)", 288),
        ("clothes", "Clothes", "Clothes and accessories for the wardrobe and sample projects", 76),
        ("characters", "Characters", "One additional female character with rig, hair and textures", 22),
    ] {
        let sha256 = Digest::of(id.as_bytes());
        list.modules.push(Module {
            id: id.into(), name: name.into(), about: about.into(),
            needs: vec!["engine".into()], always: false, restart: false,
            files: vec![Entry { name: Name::new(format!("samples/{id}/project.hor")).unwrap(), size: (load + 12) * MEGA, sha256, top: false, run: false }],
        });
        list.packs.push(Pack { address: format!("{id}.zst"), size: load * MEGA, sha256: Digest::of(format!("{id} pack").as_bytes()), files: vec![sha256], from: None });
    }
    let mut shared = list.module("grounds").unwrap().files[0].clone();
    shared.name = Name::new("samples/forest/terrain.exe").unwrap();
    list.modules.iter_mut().find(|module| module.id == "forest").unwrap().files.push(shared);
    // Independent rounding would also make the visible shares disagree with the footer.
    for pack in list.packs.iter_mut().take(3) {
        pack.size += 49_000;
    }
}

fn overview(modules: &[&str]) -> Overview {
    let modules: Vec<String> = modules.iter().map(|id| (*id).to_owned()).collect();
    let installed = Installed { version: "5.0.0".into(), list: list("5.0.0"), wanted: modules.clone(), bytes: 329 * MEGA, next: None, before: Some(("4.9.9".into(), 252 * MEGA)), looked: Some(1), modules };
    Overview {
        root: std::env::temp_dir().join("HexRS Setup Test"),
        kind: if installed.modules.is_empty() { Folder::Free } else { Folder::Ours },
        free: 418_000 * MEGA,
        installed: (!installed.modules.is_empty()).then_some(installed),
        earlier: None,
        options: Options::default(),
        runs: true,
        is_inside: true,
        is_offline: false,
    }
}

struct Window {
    engine: GameEngine,
    jobs: Receiver<Job>,
    says: Sender<Say>,
}

impl Window {
    fn new(line: &[&str], tab: Option<Tab>) -> Self {
        let line: Vec<String> = line.iter().map(|word| (*word).to_owned()).collect();
        let order = if line.first().is_some_and(|word| word == "--target") { Order::default() } else { hexrs_setup::cli::read(&line).unwrap() };
        let (worker, jobs, says) = Worker::apart();
        let mut engine = GameEngine::new(crate::config());
        engine.resize(crate::page::SIZE, 1.0);
        engine.start(Setup::new(order, tab, line, worker, Bell::default()));
        engine.tick(0.016);
        Self { engine, jobs, says }
    }

    fn setup(&self) -> &Setup {
        self.engine.scenes.active::<Setup>().unwrap()
    }

    fn say(&mut self, say: Say) {
        self.says.send(say).unwrap();
        self.tick();
    }

    fn tick(&mut self) {
        // One to hear it and one to stand in its place.
        self.engine.tick(0.016);
        self.engine.tick(0.016);
        self.is_sound();
    }

    fn asked(&self) -> Option<Job> {
        self.jobs.try_iter().last()
    }

    fn press(&mut self, name: &str) {
        let act = self.setup().shown.named(name).unwrap_or_else(|| panic!("{:?} has no {name}, but {:?}", self.setup().view, self.setup().shown.controls));
        let id = self.setup().shown.control(&act).unwrap();
        let at = self.setup().ui.bounds(id).unwrap().center();
        for event in [InputEvent::moved(at), InputEvent::mouse(MouseButton::Left, true, at), InputEvent::mouse(MouseButton::Left, false, at)] {
            self.engine.push_input(event);
            self.engine.tick(0.016);
        }
        self.tick();
    }

    fn enter(&mut self) {
        self.key(Key::Enter);
    }

    fn key(&mut self, key: Key) {
        for down in [true, false] {
            self.engine.push_input(InputEvent::key(key, down));
            self.engine.tick(0.016);
        }
        self.tick();
    }

    /// Everything on the page is in the window, nothing lies over something else, and each control has a name.
    fn is_sound(&self) {
        let setup = self.setup();
        let view = &setup.view;
        let viewport = setup.shown.slot(Slot::ModuleList);
        let visible = |id| {
            let area = setup.ui.bounds(id).unwrap();
            match viewport.filter(|parent| setup.ui.parent(id) == Some(*parent)) {
                Some(parent) => area.intersection(setup.ui.bounds(parent).unwrap()),
                None => Some(area),
            }
        };
        let areas: Vec<Rect> = setup.shown.all().iter().filter_map(|id| visible(*id)).collect();
        for area in &areas {
            assert!(area.x >= 290.0 && area.right() <= 892.0 && area.y >= 38.0 && area.bottom() <= 600.5, "{view:?}: {area:?} is outside");
            // The foot begins under everything else.
            assert!(area.bottom() <= FOOT + 0.5 || area.y >= FOOT, "{view:?}: {area:?} lies over the foot");
        }
        let controls: Vec<(Rect, &str)> = setup.shown.controls.iter().filter_map(|(id, _, name)| Some((visible(*id)?, name.as_str()))).collect();
        for (at, (area, name)) in controls.iter().enumerate() {
            assert!(!name.trim().is_empty(), "{view:?}: a control without a name");
            for (other, theirs) in &controls[at + 1..] {
                let shared = area.intersection(*other).filter(|shared| shared.width > 0.5 && shared.height > 0.5);
                assert!(shared.is_none(), "{view:?}: {name} and {theirs} lie over each other");
            }
        }
    }

    fn first() -> Self {
        let mut window = Self::new(&[], None);
        assert!(matches!(window.asked(), Some(Job::Look(_))));
        window.say(Say::Looked(Ok(Box::new(overview(&[])))));
        assert!(matches!(window.asked(), Some(Job::List(_))));
        window.say(listed(list("5.0.0"), vec![], false));
        window
    }

    fn managed(tab: Tab) -> Self {
        let mut window = Self::new(&[], Some(tab));
        window.say(Say::Looked(Ok(Box::new(overview(&["hexrs", "hidl", "engine", "browser"])))));
        assert!(matches!(window.asked(), Some(Job::Check(_))));
        assert_eq!(window.setup().view, View::Manage(tab));
        window
    }

    fn order(&self) -> Order {
        match self.asked() {
            Some(Job::Do(order)) => order,
            other => panic!("{other:?} isn't an order"),
        }
    }
}

fn trouble(help: Help) -> Trouble {
    let file = (help == Help::Refused).then(|| "hexrs-engine-5.0.0.zst".to_owned());
    Trouble { help, says: "hexrs-engine-5.0.0.zst doesn't match the signed list. It was deleted and not unpacked.".into(), file, code: 20 }
}

#[test]
fn enter_installs_everything_and_the_sun_follows() {
    let mut window = Window::first();
    assert_eq!(window.setup().view, View::First);
    window.enter();
    let order = window.order();
    assert_eq!((order.what, order.modules.unwrap().len()), (What::Install, 6));
    assert_eq!(window.setup().view, View::Runs);
    window.say(Say::Loaded { done: 20 * MEGA, all: 146 * MEGA });
    window.say(Say::InPlace("hexrs".into()));
    window.say(Say::Loaded { done: 40 * MEGA, all: 146 * MEGA });
    let run = window.setup().run.as_ref().unwrap();
    assert_eq!(run.title(), "40 MB of 146 MB");
    assert!(run.steps[0].is_done && !run.steps[1].is_done);
    window.say(Say::Done(Ok(Outcome::Is(Done::Now, "5.0.0".into(), window.setup().root()))));
    assert_eq!(window.setup().view, View::Finished);
    assert!(window.setup().shown.named("Start Hex").is_some());
}

#[test]
fn bistro_is_an_unchecked_download_in_online_setup() {
    let mut window = Window::new(&[], None);
    window.say(Say::Looked(Ok(Box::new(overview(&[])))));
    let mut list = list("5.0.0");
    release_samples(&mut list);
    let total = hexrs_setup::overview::load_of(&list, &list.modules.iter().map(|module| module.id.clone()).collect::<Vec<_>>());
    window.say(listed(list, vec![], false));
    assert_eq!(window.setup().wanted().len(), 9);
    assert_eq!(window.setup().sizes(&window.setup().wanted())[0], total - 288 * MEGA);
    window.press("Custom...");
    window.is_sound();
    let setup = window.setup();
    let row = setup.shown.control(&Act::Module("bistro".into())).unwrap();
    let row = setup.ui.get::<Row>(row).unwrap();
    assert_eq!((row.mark, row.right[0].as_str()), (Mark::Check(false), "288 MB"));
    let fixed = |window: &Window| [Slot::Shares, Slot::Foot].map(|slot| {
        let setup = window.setup();
        setup.ui.bounds(setup.shown.slot(slot).unwrap()).unwrap()
    });
    let anchors = fixed(&window);
    window.key(Key::End);
    let setup = window.setup();
    let list_box = setup.ui.bounds(setup.shown.slot(Slot::ModuleList).unwrap()).unwrap();
    let last = setup.ui.bounds(setup.shown.control(&Act::Module("characters".into())).unwrap()).unwrap();
    assert!(last.bottom() <= list_box.bottom() + 0.5);
    assert_eq!(fixed(&window), anchors);
    window.press("Bistro Sample");
    assert!(window.setup().wanted().contains(&"bistro".into()));
    window.is_sound();
    let setup = window.setup();
    let chart = setup.shown.slot(Slot::Shares).unwrap();
    let bounds = setup.ui.bounds(chart).unwrap();
    let shares = setup.ui.get::<Shares>(chart).unwrap();
    let rows: Vec<_> = setup.shown.all().iter().filter_map(|id| setup.ui.get::<Row>(*id)).collect();
    let mut colors = Vec::new();
    for ((name, _, _), (area, color)) in shares.0.iter().zip(shares.segments(bounds)) {
        assert!(area.x >= bounds.x && area.right() <= bounds.right() && area.width > 0.0);
        assert!(!colors.contains(&color), "{name} uses another module's color");
        assert_eq!(rows.iter().find(|row| &row.name == name).unwrap().share_color, Some(color));
        colors.push(color);
    }
    assert_eq!(colors.len(), 10);
    let megabytes = |said: &str| said.split_whitespace().next().unwrap().parse::<f64>().unwrap();
    let shown: f64 = rows.iter().filter(|row| matches!(row.mark, Mark::Fixed | Mark::Check(true)))
        .map(|row| megabytes(&row.right[0])).sum();
    let footer = setup.ui.get::<FootNote>(setup.shown.slot(Slot::Foot).unwrap()).unwrap();
    assert!((shown - megabytes(&footer.0)).abs() < 1e-6);
    let forest = rows.iter().find(|row| row.name == "Forest Sample").unwrap();
    assert_eq!(forest.right[0], "44 MB", "Terrain Textures already brings the shared pack");
    assert_eq!(shares.0.iter().map(|(_, bytes, _)| *bytes).sum::<u64>(), total);
}

#[test]
fn offline_setup_leaves_bistro_for_modules_and_updates() {
    let note = "Bistro Sample isn't included. After installation, add it in Hex under Help > Modules and Updates.";
    let mut list = list("5.0.0");
    release_samples(&mut list);
    let mut window = Window::new(&[], None);
    window.say(Say::Looked(Ok(Box::new(overview(&[])))));
    window.say(listed(list.clone(), vec!["bistro".into()], true));
    assert_eq!(window.setup().bundle_note().as_deref(), Some(note));
    window.is_sound();
    window.press("Custom...");
    window.is_sound();
    assert!(window.setup().shown.named("Bistro Sample").is_none());
    assert!(window.setup().shown.slot(Slot::Shares).is_none());
    let setup = window.setup();
    let label = setup.ui.get::<Label>(setup.shown.slot(Slot::Note).unwrap()).unwrap();
    assert_eq!(label.text(), note);
    assert!(setup.shown.all().iter().filter_map(|id| setup.ui.get::<Row>(*id)).all(|row| row.right.len() == 1));
    window.key(Key::PageDown);
    let setup = window.setup();
    let list_box = setup.ui.bounds(setup.shown.slot(Slot::ModuleList).unwrap()).unwrap();
    let last = setup.ui.bounds(setup.shown.control(&Act::Module("characters".into())).unwrap()).unwrap();
    assert!(last.bottom() <= list_box.bottom() + 0.5);

    let mut overview = overview(&["hexrs", "hidl", "engine", "grounds"]);
    overview.is_offline = true;
    overview.installed.as_mut().unwrap().list = list;
    let mut window = Window::new(&[], Some(Tab::Modules));
    window.say(Say::Looked(Ok(Box::new(overview))));
    window.is_sound();
    let setup = window.setup();
    let row = setup.shown.control(&Act::Module("bistro".into())).unwrap();
    let row = setup.ui.get::<Row>(row).unwrap();
    assert_eq!((row.mark, row.right[0].as_str()), (Mark::Check(false), "288 MB"));
    window.key(Key::End);
    window.press("Bistro Sample");
    window.press("Terrain Textures");
    window.is_sound();
    assert_eq!(window.setup().changes(), [vec!["bistro".to_owned()], vec!["grounds".to_owned()]]);
}

#[test]
fn an_offline_update_names_the_module_it_needs_to_download() {
    let mut window = Window::managed(Tab::Update);
    window.say(Say::Checked(Ok(Some((Box::new(list("5.0.1")), Offer { version: "5.0.1".into(), load: 3 * MEGA, skipped: false, ready: false })))));
    window.press("Update");
    window.say(Say::BundleDownload(vec!["Bistro Sample".into()]));
    window.say(Say::Waits { seconds: 20, why: "timed out".into() });
    let note = "This offline installer needs to download Bistro Sample before it can continue.";
    assert_eq!(window.setup().run.as_ref().unwrap().below(), note);
    window.say(Say::Done(Err(trouble(Help::Connection))));
    let setup = window.setup();
    let below = setup.ui.get::<Label>(setup.shown.slot(Slot::Below).unwrap()).unwrap();
    assert_eq!(below.text(), note);
}

#[test]
fn a_module_brings_what_it_needs_and_takes_what_needs_it() {
    let mut window = Window::first();
    window.press("Code Only");
    assert_eq!(window.setup().wanted(), ["hexrs", "hidl"]);
    window.press("Custom...");
    assert_eq!((window.setup().kit, &window.setup().view), (Kit::Own, &View::Choose));
    window.press("Browser Publishing");
    assert_eq!(window.setup().wanted(), ["hexrs", "hidl", "engine", "browser"]);
    assert_eq!(window.setup().needed, [("engine".to_owned(), "Browser Publishing".to_owned())]);
    window.press("HIDL");
    assert_eq!(window.setup().wanted(), ["hexrs"]);
    window.press("Back");
    assert_eq!(window.setup().kit, Kit::Own, "what was chosen stays");
    window.enter();
    assert_eq!(window.order().modules.unwrap(), ["hexrs"]);
}

#[test]
fn the_switches_are_part_of_the_order() {
    let mut window = Window::first();
    window.press("Options");
    let (_, commands, _) = crate::texts::HERE.switches.iter().find(|(option, ..)| *option == "command").unwrap();
    window.press(commands);
    window.press("Check for updates at every third start");
    window.enter();
    let options = window.order().options;
    assert!(options.contains(&("command", false)) && options.contains(&("look", false)) && options.contains(&("start-menu", true)));
}

#[test]
fn without_a_connection_it_can_be_asked_again() {
    let mut window = Window::new(&[], None);
    window.say(Say::Looked(Ok(Box::new(overview(&[])))));
    window.say(Say::Listed(Err(trouble(Help::Connection))));
    let _ = window.asked();
    window.enter();
    assert!(matches!(window.asked(), Some(Job::List(_))));
    window.say(listed(list("5.0.0"), vec![], false));
    assert!(window.setup().shown.named("Install").is_some());
}

#[test]
fn a_broken_connection_can_be_tried_again_left_or_done_without() {
    let begins = || {
        let mut window = Window::first();
        window.enter();
        let _ = window.asked();
        window.say(Say::Loaded { done: 33 * MEGA, all: 146 * MEGA });
        window.say(Say::InPlace("hexrs".into()));
        window.say(Say::Waits { seconds: 20, why: "timed out".into() });
        window
    };
    let stopped = || Say::Done(Err(trouble(Help::Stopped)));
    let mut window = begins();
    window.press("Try Now");
    window.say(stopped());
    assert_eq!((window.order().what, &window.setup().view), (What::Install, &View::Runs));
    let mut window = begins();
    window.press("Cancel");
    window.say(stopped());
    assert!(matches!(window.asked(), Some(Job::Look(_))));
    // Hex isn't really in the folder of the test, so there is no button to finish without the rest.
    assert!(window.setup().shown.named("Finish Without the Rest").is_none());
}

#[test]
fn the_window_stays_until_the_thread_has_stopped() {
    let mut window = Window::first();
    window.enter();
    window.say(Say::Loaded { done: MEGA, all: 146 * MEGA });
    assert!(!window.engine.close_requested());
    window.say(Say::Done(Err(trouble(Help::Stopped))));
    assert!(window.engine.exiting());
    let mut window = Window::first();
    assert!(window.engine.close_requested());
}

#[test]
fn modules_are_added_and_removed() {
    let mut window = Window::managed(Tab::Modules);
    window.press("Terrain Textures");
    window.press("Browser Publishing");
    assert_eq!(window.setup().changes(), [vec!["grounds".to_owned()], vec!["browser".to_owned()]]);
    window.enter();
    let order = window.order();
    assert_eq!((order.what, order.add, order.remove), (What::Change, vec!["grounds".to_owned()], vec!["browser".to_owned()]));
    window.say(Say::Done(Ok(Outcome::Is(Done::Now, "5.0.0".into(), window.setup().root()))));
    let end = window.setup().end.as_ref().unwrap();
    assert_eq!((&end.added, &end.removed), (&vec!["Terrain Textures".to_owned()], &vec!["Browser Publishing".to_owned()]));
}

#[test]
fn an_update_shows_what_is_new_before_it_is_loaded() {
    let mut window = Window::managed(Tab::Update);
    let offer = |ready| Say::Checked(Ok(Some((Box::new(list("5.0.1")), Offer { version: "5.0.1".into(), load: 3_400_000, skipped: false, ready }))));
    window.say(offer(false));
    window.enter();
    assert_eq!(window.order().what, What::Update);
    window.say(Say::Loaded { done: MEGA, all: 4 * MEGA });
    window.say(Say::Done(Ok(Outcome::Is(Done::NextStart, "5.0.1".into(), window.setup().root()))));
    assert_eq!(window.setup().view, View::Finished);
    let mut window = Window::managed(Tab::Update);
    window.say(offer(true));
    window.press("Skip This Version");
    assert_eq!(window.order().what, What::Skip);
    window.say(Say::Done(Ok(Outcome::Is(Done::Nothing, "5.0.0".into(), window.setup().root()))));
    assert_eq!(window.setup().view, View::Manage(Tab::Update));
}

#[test]
fn the_tabs_and_the_switches_of_an_installation() {
    let mut window = Window::managed(Tab::Installation);
    window.press("Check for updates at every third start");
    let order = window.order();
    assert_eq!((order.what, order.options), (What::Options, vec![("look", false)]));
    window.press("Repair");
    assert_eq!(window.order().what, What::Repair);
    for tab in Tab::ALL {
        Window::managed(tab);
    }
}

/// What can't be undone and what isn't signed by us has a careful answer, and that is the one that Enter gives.
#[test]
fn enter_does_the_careful_thing() {
    let mut window = Window::new(&["--uninstall"], None);
    window.say(Say::Looked(Ok(Box::new(overview(&["hexrs", "hidl"])))));
    assert_eq!(window.setup().view, View::Uninstall);
    let _ = window.asked();
    window.enter();
    assert!(window.asked().is_none() && window.engine.exiting());
    let mut window = Window::new(&["--uninstall"], None);
    window.say(Say::Looked(Ok(Box::new(overview(&["hexrs", "hidl"])))));
    window.press("Uninstall");
    let order = window.order();
    assert_eq!((order.what, order.recycle_settings), (What::Uninstall, false), "without being asked the settings stay");
    window.say(Say::Done(Ok(Outcome::Uninstalled(Left { files: vec!["mine.txt".into()], settings: Some(std::env::temp_dir()) }))));
    assert_eq!(window.setup().view, View::Uninstalled);

    let mut window = Window::first();
    window.enter();
    let _ = window.asked();
    window.say(Say::Done(Err(trouble(Help::Refused))));
    window.enter();
    assert!(window.asked().is_none() && window.engine.exiting());
}

#[test]
fn every_fault_has_a_page() {
    for help in [Help::Refused, Help::Older, Help::Installer, Help::Room, Help::Connection, Help::Folder, Help::Close, Help::Again] {
        let mut window = Window::first();
        window.enter();
        let _ = window.asked();
        window.say(Say::Loaded { done: 33 * MEGA, all: 146 * MEGA });
        window.say(Say::InPlace("hexrs".into()));
        window.say(Say::Done(Err(trouble(help))));
        assert_eq!(window.setup().view, View::Wrong);
        if window.setup().shown.named("Try Again").is_some() {
            window.press("Try Again");
            assert_eq!(window.order().what, What::Install);
        }
    }
}

/// Hex 4.0.9 starts the installer with a command line of its own, and then there is nothing to choose.
#[test]
fn an_update_from_hex_4_asks_nothing() {
    let old = std::env::temp_dir().join("Hex 4").to_string_lossy().into_owned();
    let mut window = Window::new(&["--target", &old, "--version", "5.0.0"], None);
    assert_eq!(window.setup().view, View::Runs);
    assert!(matches!(window.asked(), Some(Job::Serve(_))));
    window.say(listed(list("5.0.0"), vec![], false));
    assert_eq!(window.setup().run.as_ref().unwrap().steps.len(), 6);
    window.say(Say::Loaded { done: MEGA, all: 146 * MEGA });
    window.say(Say::Done(Ok(Outcome::Is(Done::Now, "5.0.0".into(), window.setup().root()))));
    assert!(window.engine.exiting(), "Hex was started by the thread");
    let mut window = Window::new(&["--target", &old, "--uninstall"], None);
    assert_eq!(window.setup().view, View::Uninstall);
    window.press("Uninstall");
    assert!(matches!(window.asked(), Some(Job::Serve(_))));
}

#[test]
fn what_needs_the_engine_goes_and_comes_with_it() {
    let mut window = Window::first();
    window.press("Custom...");
    let has = |window: &Window, id: &str| window.setup().chosen.iter().any(|has| has == id);
    window.press("Engine");
    assert!(!has(&window, "engine") && !has(&window, "browser"));
    window.press("Browser Publishing");
    assert!(has(&window, "engine") && has(&window, "browser"));
}

#[test]
fn hex_starts_once_and_the_window_goes_when_it_has() {
    let mut window = Window::first();
    window.enter();
    let _ = window.asked();
    window.say(Say::Done(Ok(Outcome::Is(Done::Now, "5.0.0".into(), window.setup().root()))));
    window.press("Start Hex");
    assert!(matches!(window.asked(), Some(Job::Start(_))));
    window.press("Start Hex");
    assert!(window.asked().is_none() && !window.engine.exiting());
    window.say(Say::Started(Ok(())));
    assert!(window.engine.exiting());
}

/// Measuring them can take a while, and until then they stay.
#[test]
fn the_settings_are_asked_about_when_they_are_measured() {
    let mut window = Window::new(&["--uninstall"], None);
    window.say(Say::Looked(Ok(Box::new(overview(&["hexrs", "hidl"])))));
    assert!(matches!(window.asked(), Some(Job::Settings(_))));
    assert!(window.setup().shown.named(crate::texts::HERE.trash.0).is_none());
    window.say(Say::Settings(Some((std::env::temp_dir(), 64 * MEGA))));
    assert!(window.setup().shown.named(crate::texts::HERE.trash.0).is_some());
    let ui = &window.setup().ui;
    let cancel = window.setup().shown.control(&Act::Keep);
    assert!(ui.focused() == cancel && ui.focus_visible(), "the ring shows what Enter does");
}

/// Two modules of the trial release have a file in common, and the sum has to be the one that the download counts to.
#[test]
fn a_download_that_two_modules_need_counts_once() {
    let mut list = list("5.0.0");
    let of_the_first = list.modules[0].files[0].clone();
    list.modules[1].files.push(of_the_first);
    let both = [list.modules[0].id.clone(), list.modules[1].id.clone()];
    let packs = list.packs[0].size + list.packs[1].size;
    assert_eq!(hexrs_setup::overview::load_of(&list, &both), packs);
}

#[test]
fn a_window_keeps_its_title_while_it_updates() {
    let mut window = Window::managed(Tab::Update);
    let title = |window: &Window| window.setup().ui.get::<crate::art::Side>(window.setup().side).unwrap().title.to_string();
    assert_eq!(title(&window), "Modules and Updates");
    window.say(Say::Checked(Ok(Some((Box::new(list("5.0.1")), Offer { version: "5.0.1".into(), load: 3 * MEGA, skipped: false, ready: false })))));
    window.press("Update");
    window.tick();
    assert_eq!((title(&window).as_str(), &window.setup().view), ("Modules and Updates", &View::Runs));
}

#[test]
fn a_line_with_a_page_is_for_the_window() {
    let mut line: Vec<String> = ["--page", "update", "--into", "D:/Hex"].map(str::to_owned).into();
    assert_eq!(crate::page_of(&mut line), Some(Tab::Update));
    assert_eq!(line, ["--into", "D:/Hex"]);
    assert_eq!(Window::managed(Tab::Update).setup().shown.named("Close"), Some(Act::Close));
}
