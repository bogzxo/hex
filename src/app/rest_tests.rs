//! A window that nobody touches and in which nothing works draws no frames.
//!
//! It is counted, so it says the same on every computer. Every view is opened and then left alone for a second, in which the
//! window sleeps as long as it asks to. What draws more frames than a caret needs never rests, and the failure names the lines
//! that asked for them.
//!
//! The other half is that a window at rest still hears what comes. Here it sleeps like the real one, so an answer that wakes
//! nobody never shows, however long the test waits.

use std::fs;
use std::path::Path;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use horizon_input::Key;
use horizon_ui::commands::KeyStroke;
use horizon_ui::costs;

use super::engine_mode::window::workspace;
use super::shortcut_tests::{TEXT, app, press, with_a_file};
use super::typing_tests::Window;
use crate::HexApp;
use crate::answers::WAKES;
use crate::bridge::{AppAction, BottomTab, SidebarView};
use crate::engine::EngineWorkspaceView;
use crate::search::SearchPanel;
use crate::workspace::ExplorerPanel;

/// So long it is watched.
const LOOKS: Duration = Duration::from_secs(1);
/// A caret turns twice in that time. This engine lets a quarter of a second pass with a frame at most, so it takes a few for each.
const FEW: usize = 8;
/// A terminal starts, a list is read, a panel slides in.
const SETTLES: Duration = Duration::from_secs(20);
const ESCAPE: KeyStroke = KeyStroke::new(Key::Escape, false, false, false);

/// Draws for a second what the window asks for, and says how many frames that were.
fn frames_of_a_second(window: &mut Window) -> usize {
    let began = Instant::now();
    let (mut last, mut frames) = (began, 0);
    while let Some(wait) = window.0.take_next_frame() {
        let left = LOOKS.saturating_sub(began.elapsed());
        if left.is_zero() {
            break;
        }
        std::thread::sleep(wait.clamp(Duration::from_millis(5), left.max(Duration::from_millis(5))));
        window.0.tick(last.elapsed().as_secs_f32());
        last = Instant::now();
        frames += 1;
    }
    frames
}

/// Until the window rests, or who keeps it awake.
fn rests(window: &mut Window) -> Result<(), String> {
    let end = Instant::now() + SETTLES;
    loop {
        // What came from another thread is taken in by a frame, as the window is woken for it.
        window.frame();
        costs::take_askers();
        let frames = frames_of_a_second(window);
        if frames <= FEW {
            return Ok(());
        }
        if Instant::now() > end {
            let askers = costs::take_askers();
            let named = askers.iter().take(6).map(|asker| format!("    {} times in {:.3} s {}", asker.times, asker.soonest, asker.place));
            return Err(format!("{frames} frames in a second\n{}", named.collect::<Vec<_>>().join("\n")));
        }
    }
}

/// Opens each and leaves it alone. With `closes` Escape is pressed before the next one.
fn all_rest(window: &mut Window, opens: Vec<AppAction>, closes: bool) {
    costs::set_on(true);
    let mut restless = Vec::new();
    for action in opens {
        let name = format!("{action:?}");
        app(window).dispatch(action);
        if let Err(who) = rests(window) {
            restless.push(format!("{name}: {who}"));
        }
        if closes {
            press(window, ESCAPE);
        }
    }
    costs::set_on(false);
    assert!(restless.is_empty(), "{} views never rest:\n{}", restless.len(), restless.join("\n"));
}

fn commands(ids: &[&str]) -> Vec<AppAction> {
    ids.iter().map(|id| AppAction::RunCommand((*id).to_owned())).collect()
}

#[test]
fn a_window_with_a_folder_and_a_file_rests() {
    let (mut window, folder) = with_a_file("rest-file");
    costs::set_on(true);
    let rested = rests(&mut window);
    costs::set_on(false);
    drop(window);
    let _ = fs::remove_dir_all(folder);
    assert_eq!(rested, Ok(()));
}

#[test]
fn every_view_of_the_side_bar_and_of_the_panel_rests() {
    let (mut window, folder) = with_a_file("rest-panels");
    let mut opens: Vec<AppAction> = SidebarView::ALL.into_iter().map(AppAction::ShowSidebarView).collect();
    opens.extend(commands(&["test.explorer"]));
    opens.extend(BottomTab::ALL.into_iter().map(AppAction::ShowBottomTab));
    all_rest(&mut window, opens, false);
    drop(window);
    let _ = fs::remove_dir_all(folder);
}

#[test]
fn every_window_over_the_code_rests() {
    let (mut window, folder) = with_a_file("rest-windows");
    let mut opens = vec![AppAction::ToggleCommandPalette, AppAction::OpenQuickOpen, AppAction::OpenGoToLine, AppAction::FindInFile];
    opens.extend(commands(&["extensions.manager", "project.new", "view.settings", "help.about", "help.hidl"]));
    all_rest(&mut window, opens, true);
    drop(window);
    let _ = fs::remove_dir_all(folder);
}

#[test]
fn every_workspace_rests() {
    let (mut window, folder) = with_a_file("rest-workspaces");
    // No scene in 3D, which asks for frames until a renderer has drawn it, and there is none here.
    let scene = folder.join("project/Flat.scene.hor");
    fs::write(&scene, FLAT).expect("a scene");
    let mut opens = vec![AppAction::OpenFile(scene)];
    opens.extend(commands(&["engine.enter", "engine.leave"]));
    opens.extend(commands(&["agentic.toggle", "agentic.toggle", "dusk.enter"]));
    all_rest(&mut window, opens, false);
    drop(window);
    let _ = fs::remove_dir_all(folder);
}

/// The looks of the real window at rest, see `EngineConfig::look_every`. They find nothing in a window that rests, and draw nothing.
/// The time only passes in the numbers, so ten minutes take a moment.
#[test]
fn a_look_finds_nothing_in_a_window_at_rest_and_draws_nothing() {
    const EVERY: f32 = 0.5;
    // A look right when a frame is due, as for the caret, finds what that frame would have drawn.
    const NEAR: f32 = 0.02;
    let (mut window, folder) = with_a_file("rest-looks");
    assert_eq!(rests(&mut window), Ok(()));
    // What the last frame asked for was read there already, and it is said only once.
    window.frame();
    let (mut frames, mut looks, mut found) = (0, 0, Vec::new());
    let mut until_frame = window.0.take_next_frame().map_or(f32::INFINITY, |wait| wait.as_secs_f32());
    while looks < 1200 {
        if until_frame <= EVERY + NEAR {
            window.0.tick(until_frame);
            frames += 1;
        } else {
            let (asks, askers) = costs::askers_of(|| window.0.look(EVERY));
            looks += 1;
            if asks {
                found.extend(askers.iter().filter(|asker| asker.soonest <= 0.0).map(|asker| asker.place.to_string()));
            }
            until_frame -= EVERY;
        }
        let asked = window.0.take_next_frame().map_or(f32::INFINITY, |wait| wait.as_secs_f32());
        until_frame = if until_frame <= EVERY { asked } else { until_frame.min(asked) };
    }
    drop(window);
    let _ = fs::remove_dir_all(folder);
    assert!(found.is_empty(), "{} of {looks} looks beside {frames} frames found something: {found:?}", found.len());
}

/// The Explorer, a file and a terminal beside each other, and the window with the languages over them.
#[test]
fn all_of_it_together_rests() {
    let (mut window, folder) = with_a_file("rest-together");
    costs::set_on(true);
    app(&mut window).dispatch(AppAction::ShowSidebarView(SidebarView::Explorer));
    app(&mut window).dispatch(AppAction::ShowBottomTab(BottomTab::Terminal));
    let beneath = rests(&mut window);
    app(&mut window).tools_open_server_setup();
    let with_languages = rests(&mut window);
    costs::set_on(false);
    drop(window);
    let _ = fs::remove_dir_all(folder);
    assert_eq!((beneath, with_languages), (Ok(()), Ok(())));
}

/// Sleeps as the real window does, and draws a frame only when one was asked for or a thread wakes it.
fn sleeps_until(window: &mut Window, what: &str, is_there: impl Fn(&mut HexApp) -> bool) {
    let end = Instant::now() + SETTLES;
    let mut woken = WAKES.load(Ordering::Acquire);
    let (mut last, mut asked, mut frames) = (Instant::now(), Some(Duration::ZERO), 0);
    while !is_there(app(window)) {
        assert!(Instant::now() < end, "{what} never showed in {frames} frames, the next one in {asked:?}");
        let now = WAKES.load(Ordering::Acquire);
        if now == woken && asked.is_none_or(|wait| last.elapsed() < wait) {
            std::thread::sleep(Duration::from_millis(2));
            continue;
        }
        woken = now;
        // From the beginning of one frame to that of the next, as in the real window. Without the time that a frame takes, nothing
        // that waits would ever end while something moves and asks for one frame right after the other.
        let began = Instant::now();
        window.0.tick(began.duration_since(last).as_secs_f32());
        last = began;
        frames += 1;
        asked = window.0.take_next_frame();
    }
}

fn git(project: &Path, arguments: &[&str]) {
    let mut command = horizon_tooling::process::hidden("git");
    command.arg("-C").arg(project).args(["-c", "user.name=a", "-c", "user.email=a@a", "-c", "commit.gpgsign=false"]).args(arguments);
    command.env("GIT_CONFIG_NOSYSTEM", "1").env("GIT_CONFIG_GLOBAL", project.join("no-such-config"));
    let said = command.output().expect("git runs");
    assert!(said.status.success(), "{arguments:?}: {}", String::from_utf8_lossy(&said.stderr));
}

fn lists(hex: &mut HexApp, name: &str) -> bool {
    let panel = hex.explorer_panel.expect("the Explorer");
    let has = |panel: &ExplorerPanel| {
        panel.workspace().visible_rows().iter().any(|row| row.path.as_deref().is_some_and(|path| path.ends_with(name)))
    };
    hex.read_sidebar_ui(|ui| ui.get::<ExplorerPanel>(panel).is_some_and(has)).unwrap_or_default()
}

#[test]
fn a_window_at_rest_shows_what_another_program_does_to_its_files() {
    let (mut window, folder) = with_a_file("rest-disk");
    let project = folder.join("project");
    assert_eq!(rests(&mut window), Ok(()));
    fs::write(project.join("later.rs"), "// new\n").expect("a file");
    sleeps_until(&mut window, "a new file", |hex| lists(hex, "later.rs"));
    assert_eq!(rests(&mut window), Ok(()));
    fs::write(project.join("main.rs"), "// other\n").expect("written");
    let reads = |hex: &mut HexApp| hex.read_active_editor(|_, code| code.document().text().starts_with("// other")) == Some(true);
    sleeps_until(&mut window, "the text that another program wrote", reads);
    assert_eq!(rests(&mut window), Ok(()));
    fs::remove_file(project.join("later.rs")).expect("deleted");
    sleeps_until(&mut window, "that the file is gone", |hex| !lists(hex, "later.rs"));
    drop(window);
    let _ = fs::remove_dir_all(folder);
}

/// What git writes for itself wakes nobody, so a commit in a terminal is seen by the thread that looks after the repositories.
#[test]
fn a_window_at_rest_shows_a_change_and_a_commit_made_in_a_terminal() {
    let (mut window, folder) = with_a_file("rest-git");
    let project = folder.join("project");
    for arguments in [&["init", "-q"][..], &["add", "."][..], &["commit", "-q", "-m", "first"][..]] {
        git(&project, arguments);
    }
    app(&mut window).open_folder(project.clone());
    sleeps_until(&mut window, "the repository", |hex| !hex.vcs.borrow().repositories().is_empty());
    assert_eq!(rests(&mut window), Ok(()));
    fs::write(project.join("main.rs"), format!("{TEXT}// more\n")).expect("written");
    sleeps_until(&mut window, "a changed file", |hex| hex.vcs_changes() == 1);
    assert_eq!(rests(&mut window), Ok(()));
    git(&project, &["commit", "-q", "-a", "-m", "second"]);
    sleeps_until(&mut window, "commit", |hex| hex.vcs_changes() == 0);
    drop(window);
    let _ = fs::remove_dir_all(folder);
}

#[test]
fn a_window_at_rest_shows_the_end_of_a_search_and_puts_a_message_away() {
    let (mut window, folder) = with_a_file("rest-search");
    app(&mut window).dispatch(AppAction::OpenFindInFiles);
    assert_eq!(rests(&mut window), Ok(()));
    window.types("three");
    let asked = |ui: &horizon_ui::Ui, panel: Option<horizon_ui::WidgetId>| Some(ui.get::<SearchPanel>(panel?)?.state().query().to_owned());
    let hex = app(&mut window);
    assert_eq!(hex.read_sidebar_ui(|ui| asked(ui, hex.search_panel)).flatten().as_deref(), Some("three"));
    // As if the PC was busy with something else since. The frames after a key are over then, and the search still has to begin.
    hex.stirred_at = Instant::now().checked_sub(Duration::from_secs(3)).expect("the PC runs for longer");
    assert!(hex.waits().is_some_and(|wait| wait < Duration::from_millis(300)), "{:?}", hex.waits());
    let found = |hex: &mut HexApp| {
        let panel = hex.search_panel;
        let has = |ui: &horizon_ui::Ui| panel.and_then(|id| ui.get::<SearchPanel>(id)).is_some_and(|panel| !panel.state().results().is_empty());
        hex.read_sidebar_ui(has) == Some(true)
    };
    sleeps_until(&mut window, "what the search found", found);
    app(&mut window).set_status("Said once", false);
    window.frame();
    assert!(app(&mut window).shell_message_ends_ms().is_some(), "it goes away by itself");
    sleeps_until(&mut window, "that the message is gone", |hex| hex.shell_message_ends_ms().is_none());
    drop(window);
    let _ = fs::remove_dir_all(folder);
}

/// What the Engine workspace says of itself.
fn in_engine<T>(hex: &HexApp, asks: impl Fn(&EngineWorkspaceView) -> T) -> Option<T> {
    workspace!(hex).map(asks)
}

const FLAT: &str = "scene 2d\nentity A {\n    position: (1, 0),\n}\n";
const DEEP: &str = "scene 3d\nentity A {\n    position: (1, 0, 0),\n}\n";

/// The view of a 3D scene asks for its frames itself, but only from its first one on. Nobody touches anything here after the
/// scene was opened, once with the workspace closed before and once with another scene on show.
#[test]
fn a_scene_that_is_opened_gets_its_first_frame_without_anybody_touching_anything() {
    let (mut window, folder) = with_a_file("rest-first-frame");
    let scene = |name: &str, text: &str| {
        let path = folder.join("project").join(name);
        fs::write(&path, text).expect("a scene");
        path
    };
    let (deep, flat, other) = (scene("Deep.scene.hor", DEEP), scene("Flat.scene.hor", FLAT), scene("Other.scene.hor", DEEP));
    let begun = |hex: &mut HexApp| in_engine(hex, EngineWorkspaceView::has_begun_3d) == Some(true);
    assert_eq!(rests(&mut window), Ok(()));
    assert!(app(&mut window).engine_open_at(&deep, 0), "it is on show");
    sleeps_until(&mut window, "the first frame of a scene", begun);
    assert!(app(&mut window).engine_open_at(&flat, 0), "it is on show");
    assert_eq!(rests(&mut window), Ok(()), "a flat scene");
    assert!(app(&mut window).engine_open_at(&other, 0), "it is on show");
    sleeps_until(&mut window, "the first frame of another scene", begun);
    drop(window);
    let _ = fs::remove_dir_all(folder);
}

/// A thread looks at the folder of the project and wakes the window, which has no clock of its own for it.
#[test]
fn the_engine_workspace_at_rest_shows_what_another_program_does_to_the_project() {
    let (mut window, folder) = with_a_file("rest-engine-disk");
    let project = folder.join("project");
    let scene = project.join("Flat.scene.hor");
    fs::write(&scene, FLAT).expect("a scene");
    assert!(app(&mut window).engine_open_at(&scene, 0), "it is on show");
    sleeps_until(&mut window, "the files of the project", |hex| in_engine(hex, |view| view.lists_file("Flat.scene.hor")) == Some(true));
    assert_eq!(rests(&mut window), Ok(()));
    assert_eq!(app(&mut window).engine_poll_delay(), None, "nothing wakes it by the clock");

    let lists = |hex: &mut HexApp| in_engine(hex, |view| view.lists_file("Later.scene.hor")) == Some(true);
    fs::write(project.join("Later.scene.hor"), FLAT).expect("a scene");
    sleeps_until(&mut window, "a new file", lists);
    assert_eq!(rests(&mut window), Ok(()));

    let written = FLAT.replace("(1, 0)", "(25, 0)");
    fs::write(&scene, &written).expect("written");
    let reads = |hex: &mut HexApp| in_engine(hex, |view| view.document_text() == Some(written.as_str())) == Some(true);
    sleeps_until(&mut window, "the scene that another program wrote", reads);
    assert_eq!(rests(&mut window), Ok(()));

    fs::remove_file(project.join("Later.scene.hor")).expect("deleted");
    sleeps_until(&mut window, "that the file is gone", |hex| !lists(hex));
    assert_eq!(rests(&mut window), Ok(()));
    assert_eq!(app(&mut window).engine_poll_delay(), None, "nothing wakes it by the clock");
    drop(window);
    let _ = fs::remove_dir_all(folder);
}
