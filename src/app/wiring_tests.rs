//! Tests of how the parts are joined inside the running app, with a data folder of their own.

use std::fs;
use std::path::{Path, PathBuf};

use horizon::ui::platform::AppearancePreferences;

use crate::HexApp;
use crate::app::args::{FileArg, LaunchOptions};
use crate::bridge::AppAction;

/// A folder under the system's temporary one, removed again when the test ends.
struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!("hex-wiring-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("a temporary folder");
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn started(data: &Path) -> HexApp {
    let mut app = HexApp::new(LaunchOptions::default());
    app.session_startup(Some(data.to_path_buf()), None, None);
    app
}

#[test]
fn less_motion_and_transparency_are_as_the_system_asks() {
    let folder = Folder::new("system-asks");
    let mut app = started(&folder.path().join("data"));
    app.settings.borrow_mut().material = "mica".into();
    app.theme.set_backdrop_active(true);
    app.preferences_on_focus_changed(true);
    let glass = app.theme.backdrop_translucent();
    assert_eq!(glass, cfg!(windows));
    assert!(!app.ui.appearance().reduce_motion);

    let calm = AppearancePreferences { reduce_motion: true, reduce_transparency: true, ..Default::default() };
    app.window_focused = true;
    app.preferences_follow_system(&calm);
    assert!(app.ui.appearance().reduce_motion && !app.theme.backdrop_translucent());
    app.preferences_follow_system(&AppearancePreferences::default());
    assert!(!app.ui.appearance().reduce_motion);
    assert_eq!(app.theme.backdrop_translucent(), glass);

    // Who has chosen less motion in Hex keeps it, whatever the system says.
    app.settings.borrow_mut().motion = "reduced".into();
    app.preferences_refresh();
    app.preferences_follow_system(&calm);
    app.preferences_follow_system(&AppearancePreferences::default());
    assert!(app.ui.appearance().reduce_motion);
}

/// Every tool stands there from the first start. Before Hex 5.0 a new user saw one only when it was first of use.
#[test]
fn a_new_user_sees_what_the_sheet_shows() {
    let folder = Folder::new("first-start");
    let short = folder.path().join("short.txt");
    fs::write(&short, "line\n").expect("a file");
    let mut window = super::typing_tests::Window(horizon::GameEngine::new(Default::default()));
    window.0.set_scene(started(&folder.path().join("data")));
    window.frame();
    let app = window.0.top_scene_mut::<HexApp>().expect("the app");
    app.open_file_at(short, None, None);
    window.frame();
    window.frame();
    let app = window.0.top_scene_mut::<HexApp>().expect("the app");
    let bar = app.activity_bar.expect("the activity bar");
    let names = app.ui.get::<horizon_ui::controls::Rail>(bar).expect("its entries").entries().iter().map(|entry| entry.name.as_str());
    assert_eq!(names.collect::<Vec<_>>(), ["Explorer", "Search", "Source Control", "Run and Debug", "Tests", "Settings"]);
    assert!(app.ui.is_visible(bar));
    assert!(app.outline_crumbs_height() > 0.0 && app.editor.config().minimap);
}

#[test]
fn a_folder_opens_while_the_side_bar_was_never_shown() {
    let folder = Folder::new("open-folder");
    let project = folder.path().join("project");
    fs::create_dir_all(&project).expect("a folder to open");

    let mut app = started(&folder.path().join("data"));
    app.build_ui();
    assert!(!app.sidebar_visible);
    app.open_folder(project.clone());
    assert!(app.sidebar_visible);
    assert_eq!(app.workspace_folders(), vec![project]);
}

#[test]
fn a_zoomed_editor_is_zoomed_again_after_a_restart() {
    let folder = Folder::new("zoom");
    let mut app = started(folder.path());
    app.editor.set_zoom(1.5);
    app.preferences_on_zoom_changed();
    drop(app.session_shutdown());

    let again = started(folder.path());
    assert_eq!(again.settings.borrow().code_zoom, 1.5);
    assert_eq!(again.editor.zoom(), 1.5);
}

#[test]
fn a_dismissed_save_question_keeps_the_window_and_the_edits() {
    let folder = Folder::new("quit-prompt");
    let file = folder.path().join("note.txt");
    fs::write(&file, "old\n").expect("a file to edit");

    let mut app = started(&folder.path().join("data"));
    app.open_file_at(file.clone(), None, None);
    app.with_editor(|editor| editor.insert_text("new "));

    assert!(!app.confirm_and_shutdown());
    app.answer("Cancel");
    assert!(!app.should_quit);
    assert!(app.editor.active_tab().expect("still open").is_dirty());

    assert!(!app.confirm_and_shutdown());
    app.answer("Save");
    assert!(app.should_quit);
    let saved = fs::read_to_string(&file).expect("saved");
    assert!(saved.starts_with("new old"));
    assert!(folder.path().join("data/palette-recents.json").is_file());
}

#[test]
fn a_command_finds_the_project_that_opening_its_folder_did_not_read() {
    let folder = Folder::new("project");
    let project = folder.path().join("project");
    fs::create_dir_all(&project).expect("a folder");
    fs::write(project.join("Cargo.toml"), "[package]\nname = \"a\"\n").expect("a manifest");

    let mut app = started(&folder.path().join("data"));
    app.build_ui();
    app.open_folder(project);
    assert!(app.tools_state.project_summary.is_none());
    app.tools_run_build_task();
    let plan = app.tools_state.pending_task_plan.as_ref().expect("the usual build of such a project");
    assert!(plan.command_line.contains("cargo build"), "{}", plan.command_line);
}

#[test]
fn the_scale_option_and_the_interface_size_reach_the_engine() {
    let folder = Folder::new("scale");
    let options = LaunchOptions {
        ui_scale: Some(1.5),
        ..LaunchOptions::default()
    };
    let mut app = HexApp::new(options);
    app.session_startup(Some(folder.path().to_path_buf()), None, None);
    app.build_ui();
    app.preferences_apply();
    assert_eq!(app.interface_scale, 1.5);

    // A later edit of the setting wins over the command line.
    app.settings.borrow_mut().interface_size = 1.25;
    app.preferences_apply();
    assert_eq!(app.interface_scale, 1.25);
}

#[test]
fn a_saved_interface_size_applies_at_the_next_start() {
    let folder = Folder::new("saved-scale");
    drop(started(folder.path()).session_shutdown());
    let file = folder.path().join("settings.hor");
    let mut app = started(folder.path());
    app.settings.borrow_mut().interface_size = 1.5;
    app.preferences_apply();
    drop(app.session_shutdown());
    assert!(
        fs::read_to_string(file)
            .expect("saved")
            .contains("interface_size")
    );

    let mut again = started(folder.path());
    again.build_ui();
    again.preferences_apply();
    assert_eq!(again.interface_scale, 1.5);
}

#[test]
fn the_panels_tabs_are_quiet_until_the_panel_has_the_keyboard() {
    use horizon::ui::lists::TabStripView;

    use crate::dock::DockWorkbenchHost;

    let folder = Folder::new("quiet");
    let mut app = started(folder.path());
    app.build_ui();
    app.ensure_bottom_mounted();
    let quiet = |app: &mut HexApp| {
        app.quiet_bottom_tabs();
        let strip = app.bottom_tabs.expect("mounted");
        app.with_bottom_ui(|ui| ui.get::<TabStripView>(strip).map(TabStripView::is_quiet))
            .flatten()
            .expect("the strip")
    };
    assert!(quiet(&mut app));

    let workbench = app.workbench_host.expect("built");
    assert!(
        app.ui
            .get_mut::<DockWorkbenchHost>(workbench)
            .expect("the workbench")
            .focus_pane(crate::dock::BOTTOM_ID)
    );
    assert!(!quiet(&mut app));
}

#[test]
fn a_plain_restart_reopens_the_last_folder_and_its_tabs() {
    let folder = Folder::new("restart");
    let data = folder.path().join("data");
    let project = folder.path().join("project");
    let other = folder.path().join("other");
    fs::create_dir_all(&project).expect("a folder to open");
    fs::create_dir_all(&other).expect("another folder");
    let first = project.join("first.txt");
    let second = project.join("second.txt");
    fs::write(&first, "one\n").expect("a file");
    fs::write(&second, "two\n").expect("a second file");

    let run = |options: LaunchOptions| {
        let mut app = HexApp::new(options);
        app.test_data_dir = Some(data.clone());
        app.build_ui();
        app
    };
    let tabs = |app: &HexApp| {
        app.editor
            .tabs()
            .iter()
            .filter_map(|tab| tab.path().map(Path::to_path_buf))
            .collect::<Vec<_>>()
    };

    let mut app = run(LaunchOptions::default());
    app.open_folder(project.clone());
    app.open_file_at(first.clone(), None, None);
    app.open_file_at(second.clone(), None, None);
    app.open_file_at(first.clone(), None, None);
    drop(app.session_shutdown());

    let mut again = run(LaunchOptions::default());
    assert_eq!(again.workspace_folders(), vec![project.clone()]);
    assert_eq!(tabs(&again), vec![first.clone(), second.clone()]);
    assert_eq!(
        again.editor.active_tab().and_then(|tab| tab.path()),
        Some(first.as_path())
    );
    assert!(again.sidebar_visible);
    drop(again.session_shutdown());

    // Another folder on the command line leaves the last folder's tabs behind.
    let elsewhere = run(LaunchOptions {
        folder: Some(other.clone()),
        ..LaunchOptions::default()
    });
    assert_eq!(elsewhere.workspace_folders(), vec![other]);
    assert!(tabs(&elsewhere).is_empty());

    // The setting turns it off.
    let mut off = run(LaunchOptions::default());
    off.settings.borrow_mut().reopen_last = false;
    off.open_folder(project);
    off.open_file_at(first, None, None);
    drop(off.session_shutdown());
    let after = run(LaunchOptions::default());
    assert!(tabs(&after).is_empty());
    assert!(after.workspace_folders().is_empty());
}

#[test]
fn a_binary_file_on_the_command_line_is_asked_about() {
    let folder = Folder::new("binary-argument");
    let data = folder.path().join("data");
    let blob = folder.path().join("blob.dat");
    // Not text in any encoding, as a real binary is not.
    let bytes = [0x4d, 0x5a, 0x00, 0x80, 0xff, 0x0a];
    fs::write(&blob, bytes).expect("a binary file");

    let mut app = HexApp::new(LaunchOptions {
        files: vec![FileArg {
            path: blob.clone(),
            line: None,
            column: None,
        }],
        ..LaunchOptions::default()
    });
    app.test_data_dir = Some(data);
    app.build_ui();
    assert!(
        app.editor.active_path().is_none(),
        "nothing before the answer"
    );

    // Held back until the window has drawn, or the question would not be seen.
    let asked = std::mem::take(&mut app.ask_once_shown);
    assert!(asked.contains(&AppAction::OpenFile(blob.clone())));
    for action in asked {
        app.dispatch(action);
    }
    let asked = app.asked().expect("a question");
    assert!(asked.starts_with("blob.dat is a binary file"), "{asked}");
    app.answer("Open as Text");
    assert_eq!(app.editor.active_path(), Some(blob.as_path()));

    // The text does not hold the file's bytes, so saving must leave them alone.
    app.with_editor(|editor| editor.go_to_position(0, 0));
    app.mount_active_editor();
    app.with_mounted_editor(|editor| editor.document_mut().replace("changed"));
    app.save_active(false);
    assert_eq!(fs::read(&blob).expect("the file"), bytes);
}

#[test]
fn a_model_in_the_explorer_opens_no_box() {
    let folder = Folder::new("model-click");
    let model = folder.path().join("chair.glb");
    fs::write(&model, [0x67, 0x6c, 0x54, 0x46, 0x02, 0x00, 0x00, 0x00, 0xff]).expect("a model");
    let mut app = HexApp::new(LaunchOptions::default());
    app.test_data_dir = Some(folder.path().join("data"));
    app.build_ui();
    app.dispatch(AppAction::OpenFile(model));
    assert_eq!(app.asked(), None);
    assert!(app.editor.active_path().is_none(), "it is no text");
    assert!(app.status.message.starts_with("chair.glb is a 3D model"), "{}", app.status.message);
    let theme = folder.path().join("theme.mp3");
    fs::write(&theme, [0xff, 0xfb, 0x90, 0x00]).expect("a sound");
    app.dispatch(AppAction::OpenFile(theme));
    assert_eq!(app.status.message, "theme.mp3 is an audio file. Horizon plays Ogg and WAV files.");
}

/// macOS hands over a name with its dots apart from the letters, and finds the file under both spellings. Windows and macOS don't look at
/// the case either. Elsewhere these are other files, and nothing of it is there.
#[test]
fn a_file_has_one_tab_however_its_name_is_written() {
    const NAME: &str = "gr\u{f6}\u{df}e.rs";
    for (stands, asked) in [(NAME, "gro\u{308}\u{df}e.rs"), ("gro\u{308}\u{df}e.rs", NAME), ("small.rs", "Small.rs")] {
        for is_explorer_first in [true, false] {
            let (mut window, folder) = super::shortcut_tests::with_a_file("one-tab");
            let project = folder.join("project");
            fs::write(project.join(stands), "one\n").expect("a file");
            let other = project.join(asked);
            if other.exists() {
                let before = super::shortcut_tests::app(&mut window).editor.tabs().len();
                for is_explorer in [is_explorer_first, !is_explorer_first] {
                    if is_explorer {
                        super::shortcut_tests::app(&mut window).dispatch(AppAction::OpenFile(project.join(stands)));
                    } else {
                        window.0.files_opened(vec![other.clone()]);
                    }
                    window.frame();
                    window.frame();
                }
                let app = super::shortcut_tests::app(&mut window);
                let names: Vec<_> = app.editor.tabs().iter().map(|tab| tab.name().to_owned()).collect();
                assert_eq!(names.len(), before + 1, "{names:?}, the Explorer first: {is_explorer_first}");
            }
            drop(window);
            let _ = fs::remove_dir_all(&folder);
        }
    }
}

/// The names of the tabs, and of the one in front its path, text and whether it counts as changed.
fn front_tab(app: &mut HexApp) -> (Vec<String>, Option<PathBuf>, String, bool) {
    app.with_editor(|editor| {
        let names = editor
            .tabs()
            .iter()
            .map(|tab| tab.name().to_owned())
            .collect();
        let tab = editor.active_tab().expect("a tab");
        (
            names,
            tab.path().map(Path::to_path_buf),
            tab.document().text().to_string(),
            tab.is_dirty(),
        )
    })
}

#[test]
fn a_binary_file_opened_as_text_comes_back_as_itself_without_a_question() {
    let folder = Folder::new("binary-restart");
    // Once no text in any encoding, once UTF-8 with a NUL, and once with a bare carriage return.
    let kinds: [(&str, &[u8]); 3] = [
        ("blob.dat", &[0x4d, 0x5a, 0x00, 0x80, 0xff, 0x0a]),
        ("zero.dat", b"one\x00two\n"),
        ("return.dat", &[0x4d, 0x00, 0x0d, 0x41, 0x0d, 0x0a, 0x80]),
    ];
    for (name, bytes) in kinds {
        let data = folder.path().join(format!("data-{name}"));
        let blob = folder.path().join(name);
        fs::write(&blob, bytes).expect("a binary file");

        let run = || {
            let mut app = HexApp::new(LaunchOptions::default());
            app.test_data_dir = Some(data.clone());
            app.build_ui();
            app
        };

        let mut app = run();
        app.dispatch(AppAction::OpenFile(blob.clone()));
        app.answer("Open as Text");
        let (_, _, text, dirty) = front_tab(&mut app);
        assert!(!dirty, "{name} counts as changed at once");
        drop(app.session_shutdown());
        drop(app);

        let mut again = run();
        assert!(again.ask_once_shown.is_empty(), "{name} is asked about");
        let (names, path, restored, dirty) = front_tab(&mut again);
        assert_eq!(names, [name], "what {name} came back as");
        assert_eq!(path.as_deref(), Some(blob.as_path()));
        assert_eq!(restored, text);
        assert!(!dirty, "{name} counts as changed after a restart");

        // An edit is kept across a restart, and never reaches the file.
        again.with_editor(|editor| editor.insert_text("edited "));
        again.save_active(false);
        assert_eq!(
            fs::read(&blob).expect("the file"),
            bytes,
            "{name} was saved over"
        );
        assert!(front_tab(&mut again).3);
        drop(again.session_shutdown());
        drop(again);

        let mut third = run();
        let (names, _, edited, dirty) = front_tab(&mut third);
        assert_eq!(names, [name], "what the edited {name} came back as");
        assert!(edited.contains("edited "), "{name} lost the edit");
        assert!(dirty);
        third.save_active(false);
        assert_eq!(
            fs::read(&blob).expect("the file"),
            bytes,
            "{name} was saved over"
        );
        drop(third.session_shutdown());
    }
}

#[test]
fn a_dragged_tab_stays_where_it_was_dropped() {
    let folder = Folder::new("dragged-tab");
    let mut app = started(&folder.path().join("data"));
    for name in ["a.txt", "b.txt", "c.txt"] {
        let file = folder.path().join(name);
        fs::write(&file, name).expect("a file");
        app.dispatch(AppAction::OpenFile(file));
    }
    let names = |app: &mut HexApp| front_tab(app).0;
    assert_eq!(names(&mut app), ["a.txt", "b.txt", "c.txt"]);

    app.dispatch(AppAction::MoveTab(2, 0));
    assert_eq!(names(&mut app), ["c.txt", "a.txt", "b.txt"]);
    let front = |app: &mut HexApp| app.with_editor(|ed| ed.active_index());
    assert_eq!(front(&mut app), Some(0), "the tab in front moves along");
    app.dispatch(AppAction::SelectTab(1));
    assert_eq!(names(&mut app), ["c.txt", "a.txt", "b.txt"]);

    // A pinned tab stays first, whatever is dragged before it.
    app.with_editor(|ed| ed.pin_tab(0, true));
    app.dispatch(AppAction::MoveTab(2, 0));
    assert_eq!(names(&mut app), ["c.txt", "b.txt", "a.txt"]);
    app.dispatch(AppAction::MoveTab(7, 0));
    assert_eq!(names(&mut app), ["c.txt", "b.txt", "a.txt"]);
}
