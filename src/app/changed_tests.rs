//! A file that another program changed while it has unsaved changes here: what is asked, and what each answer does.

use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use horizon::ui::platform::{InjectableDialogs, PlatformDialogs};
use horizon_input::Key;
use horizon_ui::commands::KeyStroke;

use super::shortcut_tests::{app, press, with_a_file};
use super::typing_tests::Window;
use crate::bridge::AppAction;
use crate::engine::EngineWorkspaceView;

const SAVE: KeyStroke = KeyStroke::new(Key::S, true, false, false);

fn a_scene(x: u32) -> String {
    format!("scene 3d\nentity A {{\n    position: ({x}, 0, 0),\n}}\n")
}

/// Hex with a scene on show that was moved from 1 to 2 and isn't saved.
struct Open {
    window: Window,
    folder: PathBuf,
    scene: PathBuf,
}

impl Open {
    fn new(name: &str) -> Self {
        let (mut window, folder) = with_a_file(name);
        let scene = folder.join("project/Main.scene.hor");
        fs::write(&scene, a_scene(1)).expect("a scene");
        app(&mut window).dispatch(AppAction::RunCommand("engine.enter".into()));
        window.frame();
        let mut open = Self { window, folder, scene };
        open.put(2);
        open
    }

    fn put(&mut self, x: u32) {
        let scene = self.scene.clone();
        self.view(|view| view.move_first(&scene, &format!("({x}, 0, 0)")));
    }

    fn view<T>(&mut self, of: impl FnOnce(&mut EngineWorkspaceView) -> T) -> T {
        let app = app(&mut self.window);
        let id = app.engine_mount();
        of(app.ui.get_mut::<EngineWorkspaceView>(id).expect("the Engine workspace"))
    }

    fn on_disk(&self) -> String {
        fs::read_to_string(&self.scene).expect("the scene")
    }

    /// The unsaved texts of all scenes.
    fn unsaved(&mut self) -> Vec<(PathBuf, String)> {
        self.view(|view| view.unsaved_texts().map(|(path, _, text)| (path.to_owned(), text.into_owned())).collect())
    }

    fn until(&mut self, what: &str, is: impl Fn(&mut Self) -> bool) {
        let end = Instant::now() + Duration::from_secs(20);
        while !is(self) {
            assert!(Instant::now() < end, "{what}: {}", app(&mut self.window).shell_said());
            self.window.frame();
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn until_said(&mut self, words: &str) {
        self.until(words, |open| app(&mut open.window).shell_said().contains(words));
    }

    fn is_asked(&mut self) -> bool {
        app(&mut self.window).asked().is_some()
    }

    /// Presses a button of the question, or Escape for `None`.
    fn answer(&mut self, button: impl Into<Option<&'static str>>) {
        self.until("a question", Self::is_asked);
        match button.into() {
            Some(button) => app(&mut self.window).answer(button),
            None => app(&mut self.window).leave_question(),
        }
        self.until("the question is gone", |open| !open.is_asked());
    }
}

impl Drop for Open {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.folder);
    }
}

#[test]
fn a_scene_changed_outside_is_asked_about_and_mine_can_be_kept() {
    let mut open = Open::new("changed-mine");
    fs::write(&open.scene, a_scene(7)).expect("another program");
    open.until("noticed without saving", Open::is_asked);
    let question = app(&mut open.window).asked().expect("a question");
    assert!(question.contains("Main.scene.hor"), "{question}");
    // Nothing happens before the answer, nor when there is none.
    assert_eq!((open.on_disk(), open.unsaved()), (a_scene(7), vec![(open.scene.clone(), a_scene(2))]));
    open.answer(None);
    assert_eq!((open.on_disk(), open.unsaved()), (a_scene(7), vec![(open.scene.clone(), a_scene(2))]));
    press(&mut open.window, SAVE);
    open.answer("Keep My Version");
    open.until("written", |open| open.unsaved().is_empty());
    assert_eq!(open.on_disk(), a_scene(2));
}

#[test]
fn the_other_scene_can_be_taken_and_one_step_back_brings_mine() {
    let mut open = Open::new("changed-other");
    fs::write(&open.scene, a_scene(7)).expect("another program");
    open.answer("Reload from Disk");
    assert_eq!((open.on_disk(), open.unsaved()), (a_scene(7), vec![]));
    open.view(|view| view.history(false));
    assert_eq!(open.unsaved(), [(open.scene.clone(), a_scene(2))]);
    // That it differs from the file is known by now.
    press(&mut open.window, SAVE);
    open.until("written", |open| open.unsaved().is_empty());
    assert_eq!(open.on_disk(), a_scene(2));
}

#[test]
fn a_scene_goes_on_under_another_name() {
    let dialogs = Arc::new(InjectableDialogs::default());
    let _scope = PlatformDialogs::use_on_this_thread(dialogs.clone());
    let mut open = Open::new("changed-name");
    fs::write(&open.scene, a_scene(7)).expect("another program");
    // Nobody has to know what a scene file ends in.
    let mine = open.scene.with_file_name("Mine.scene.hor");
    dialogs.push_save_file(Some(open.scene.with_file_name("Mine").to_string_lossy().into_owned()));
    open.answer("Save As...");
    assert_eq!((open.on_disk(), fs::read_to_string(&mine).expect("a new file")), (a_scene(7), a_scene(2)));
    assert_eq!((open.view(|view| view.shown_path()), open.unsaved()), (Some(mine.clone()), vec![]));

    // The command of the File menu, without another program.
    let again = open.scene.with_file_name("Again.scene.hor");
    dialogs.push_save_file(Some(again.to_string_lossy().into_owned()));
    app(&mut open.window).dispatch(AppAction::RunCommand("engine.save_document_as".into()));
    assert_eq!(fs::read_to_string(&again).expect("a new file"), a_scene(2));
    // A file that is there and wasn't chosen by its whole name stays.
    dialogs.push_save_file(Some(open.scene.with_file_name("Mine").to_string_lossy().into_owned()));
    app(&mut open.window).dispatch(AppAction::RunCommand("engine.save_document_as".into()));
    open.until_said("Mine.scene.hor already exists");
    assert_eq!(open.view(|view| view.shown_path()), Some(again));
}

#[test]
fn a_scene_that_cannot_be_written_says_so_and_stays_unsaved() {
    let mut open = Open::new("changed-protected");
    let scene = open.scene.clone();
    let protect = |on: bool| {
        let mut rights = fs::metadata(&scene).expect("the scene").permissions();
        #[allow(clippy::permissions_set_readonly_false)]
        rights.set_readonly(on);
        fs::set_permissions(&scene, rights).expect("rights");
    };
    protect(true);
    press(&mut open.window, SAVE);
    open.until_said("Can't save Main.scene.hor: write-protected");
    open.until("a card", |open| !app(&mut open.window).shell_cards().is_empty());
    let unsaved = open.unsaved();
    protect(false);
    assert_eq!((unsaved, open.on_disk()), (vec![(open.scene.clone(), a_scene(2))], a_scene(1)));
    press(&mut open.window, SAVE);
    open.until("written", |open| open.unsaved().is_empty());
    assert_eq!(open.on_disk(), a_scene(2));
    // Nothing goes on saying that it isn't.
    open.until("taken back", |open| {
        let app = app(&mut open.window);
        app.shell_cards().is_empty() && !app.status.message.contains("Can't save")
    });
}

#[test]
fn a_script_gets_the_same_question() {
    let dialogs = Arc::new(InjectableDialogs::default());
    let _scope = PlatformDialogs::use_on_this_thread(dialogs.clone());
    for (at, button) in ["Keep My Version", "Reload from Disk", "Save As..."].into_iter().enumerate() {
        let (mut window, folder) = with_a_file(&format!("changed-script-{at}"));
        let file = folder.join("project/main.rs");
        window.types("x");
        let text = |window: &mut Window| {
            app(window).with_editor(|editor| {
                let tab = editor.active_tab().expect("a tab");
                (tab.document().text().to_string(), tab.is_dirty())
            })
        };
        let mine = text(&mut window);
        assert!(mine.1);
        fs::write(&file, "of another program\n").expect("written");
        press(&mut window, SAVE);
        let end = Instant::now() + Duration::from_secs(20);
        while app(&mut window).asked().is_none() {
            assert!(Instant::now() < end, "{}", app(&mut window).shell_said());
            window.frame();
        }
        let on_disk = || fs::read_to_string(&file).expect("the file");
        assert_eq!((on_disk().as_str(), text(&mut window)), ("of another program\n", mine.clone()));
        let other = folder.join("project/other.rs");
        if button == "Save As..." {
            dialogs.push_save_file(Some(other.to_string_lossy().into_owned()));
        }
        let asked = app(&mut window).asked().expect("a question");
        assert!(asked.contains("Editor: 1 changed line, file on disk: "), "{asked}");
        app(&mut window).answer(button);
        window.frame();
        match button {
            "Keep My Version" => assert_eq!((on_disk(), text(&mut window)), (mine.0.clone(), (mine.0, false))),
            "Save As..." => {
                assert_eq!(fs::read_to_string(&other).expect("a new file"), mine.0);
                assert_eq!((on_disk().as_str(), text(&mut window).1), ("of another program\n", false));
            }
            _ => {
                assert_eq!(text(&mut window), ("of another program\n".to_owned(), false));
                app(&mut window).with_editor(|editor| editor.active_tab_mut().expect("a tab").document_mut().undo());
                assert_eq!(text(&mut window), mine);
            }
        }
        let _ = fs::remove_dir_all(&folder);
    }
}

#[test]
fn a_deleted_scene_is_asked_about_and_written_again() {
    let mut open = Open::new("changed-deleted");
    fs::remove_file(&open.scene).expect("another program");
    open.until("noticed without saving", Open::is_asked);
    let question = app(&mut open.window).asked().expect("a question");
    assert!(question.contains("Main.scene.hor was deleted"), "{question}");
    // Without an answer everything stays as it is.
    open.answer("Not Now");
    assert!(!open.scene.exists());
    assert_eq!(open.unsaved(), [(open.scene.clone(), a_scene(2))]);
    press(&mut open.window, SAVE);
    open.answer("Save Again");
    open.until("written", |open| open.unsaved().is_empty());
    assert_eq!(open.on_disk(), a_scene(2));

    // Without unsaved changes it only says so, and saving writes the file.
    open.until("the file is known", |open| open.view(EngineWorkspaceView::knows_the_file));
    fs::remove_file(&open.scene).expect("another program");
    open.until_said("Main.scene.hor was deleted");
    assert!(!open.is_asked());
    press(&mut open.window, SAVE);
    let scene = open.scene.clone();
    open.until("written once more", |_| scene.exists());
    assert_eq!(open.on_disk(), a_scene(2));
}

#[test]
fn hex_stays_open_until_somebody_decides_about_a_rig_file() {
    let dialogs = Arc::new(InjectableDialogs::default());
    let _scope = PlatformDialogs::use_on_this_thread(dialogs.clone());
    let mut open = Open::new("changed-rig");
    let project = open.folder.join("project");
    let rig = open.view(|view| view.open_changed_rig(&project));
    let theirs = "let rig = { ragdoll: { colliders: { head: { radius: 0.2 } } } };";
    fs::write(&rig, theirs).expect("another program");
    let on_disk = || fs::read_to_string(&rig).expect("the rig file");
    // The scene is saved, the rig waits for an answer.
    app(&mut open.window).dispatch(AppAction::SaveAll);
    open.until("a question", Open::is_asked);
    let question = app(&mut open.window).asked().expect("a question");
    assert!(question.contains("giant.rig.hor"), "{question}");
    open.until("written", |open| open.unsaved().is_empty());
    open.answer(None);
    assert_eq!(on_disk(), theirs);
    assert!(!app(&mut open.window).confirm_and_shutdown(), "a question is up");
    app(&mut open.window).answer("Save");
    assert!(!app(&mut open.window).should_quit, "the other program's change is asked about first");
    assert_eq!(on_disk(), theirs);
    open.answer("Keep My Version");
    open.until("rig written", |_| on_disk().contains("bones"));
    assert!(app(&mut open.window).confirm_and_shutdown(), "nothing is left to ask");
}

/// The Rig Editor looks at its file before it writes, and while the disk is busy the text of the tab isn't there yet.
#[test]
fn saving_all_asks_about_a_rig_that_is_changed_as_text_too() {
    let mut open = Open::new("changed-rig-text");
    let project = open.folder.join("project");
    let rig = open.view(|view| view.open_changed_rig(&project));
    // Saved once, so that there is a file to open as text, and then changed back.
    open.view(|view| {
        view.save_all_aside().expect("save started");
        view.finish_saves();
    });
    let saved = fs::read_to_string(&rig).expect("the rig file");
    open.view(|view| view.history(false));
    assert!(open.view(|view| view.is_unsaved(&rig)), "the Rig Editor has something to save");
    let hex = app(&mut open.window);
    hex.open_file_at(rig.clone(), None, None);
    hex.with_editor(|editor| editor.insert_text("// by hand\n"));
    let hold = hex.editor.hold_saves();
    let (busy, is_busy) = std::sync::mpsc::channel();
    let disk = std::thread::spawn(move || {
        let _held = hold.lock().expect("the disk");
        busy.send(()).expect("somebody waits");
        // Longer than a save waits before it lets the window go on.
        std::thread::sleep(Duration::from_millis(500));
    });
    is_busy.recv().expect("busy");
    app(&mut open.window).dispatch(AppAction::SaveAll);
    disk.join().expect("no panic");
    open.until("a question", Open::is_asked);
    assert_eq!(fs::read_to_string(&rig).expect("the rig file"), format!("// by hand\n{saved}"));
}

#[test]
fn save_all_now_waits_until_the_rig_file_is_written() {
    let mut open = Open::new("save-all-now");
    let project = open.folder.join("project");
    let rig = open.view(|view| view.open_changed_rig(&project));
    let (locked, ready) = std::sync::mpsc::channel();
    let disk = std::thread::spawn(move || {
        let _hold = EngineWorkspaceView::hold_project_writer();
        locked.send(()).unwrap();
        std::thread::sleep(Duration::from_millis(500));
    });
    ready.recv().unwrap();
    app(&mut open.window).save_all_now();
    let saved = fs::read_to_string(rig).expect("the rig was written before the build could start");
    assert!(saved.contains("bones"));
    disk.join().unwrap();
}

#[test]
fn what_the_view_cannot_read_is_counted_in_the_status_bar() {
    let (mut window, folder) = with_a_file("changed-counted");
    let scene = folder.join("project/Main.scene.hor");
    let count = |window: &mut Window, wanted: usize| {
        let end = Instant::now() + Duration::from_secs(20);
        while app(window).status.errors != wanted {
            assert!(Instant::now() < end, "not {wanted} errors: {}", app(window).shell_said());
            window.frame();
            std::thread::sleep(Duration::from_millis(10));
        }
    };
    // Whole, but nothing of the engine has a size there.
    fs::write(&scene, "scene 3d\nentity A {\n    size: (1, 2, 3),\n}\n").expect("a scene");
    app(&mut window).dispatch(AppAction::RunCommand("engine.enter".into()));
    count(&mut window, 1);
    fs::write(&scene, a_scene(5)).expect("repaired");
    count(&mut window, 0);
    let _ = fs::remove_dir_all(&folder);
}

#[test]
fn a_scene_that_cannot_be_read_says_why_and_opens_once_it_is_repaired() {
    let (mut window, folder) = with_a_file("changed-cut");
    let scene = folder.join("project/Main.scene.hor");
    for (cut, why) in [("scene 3d\nentity A {\n    position: (1, 0", "line 3: unclosed '('"), ("", "the file is empty")] {
        fs::write(&scene, cut).expect("a scene that is cut off");
        app(&mut window).dispatch(AppAction::RunCommand("engine.enter".into()));
        let end = Instant::now() + Duration::from_secs(20);
        while !app(&mut window).shell_said().contains(&format!("Can't open Main.scene.hor: {why}")) {
            assert!(Instant::now() < end, "{}", app(&mut window).shell_said());
            window.frame();
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(fs::read_to_string(&scene).expect("the scene"), cut, "the file stays as it is");
    }
    fs::write(&scene, a_scene(5)).expect("repaired");
    let end = Instant::now() + Duration::from_secs(20);
    loop {
        window.frame();
        let app = app(&mut window);
        let id = app.engine_mount();
        let shown = app.ui.get::<EngineWorkspaceView>(id).expect("the Engine workspace").shown_path();
        if shown == Some(scene.clone()) && !app.status.message.contains("can't be opened") {
            break;
        }
        assert!(Instant::now() < end, "{}", app.shell_said());
        std::thread::sleep(Duration::from_millis(10));
    }
    let _ = fs::remove_dir_all(&folder);
}
