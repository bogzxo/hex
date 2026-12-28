//! Folders and files whose names have letters of more than one byte, in every part of a window that lists them.

use std::fs;
use std::path::Path;
use std::time::{Duration, Instant};

use crate::HexApp;
use crate::app::shortcut_tests::{app, with_a_file};
use crate::app::typing_tests::Window;
use crate::bridge::{AppAction, SidebarView};
use crate::search::SearchPanel;
use crate::vcs::SectionKind;
use crate::vcs::test_repository::make;
use crate::workspace::ExplorerPanel;

/// Three and four bytes before the end of these is the middle of a letter, and in the last one the ending has them too.
const NAMES: [&str; 4] = ["Café.md", "Straße.md", "日本語.md", "a.größe"];

fn until(window: &mut Window, what: &str, is: impl Fn(&mut HexApp) -> bool) {
    let end = Instant::now() + Duration::from_secs(30);
    while !is(app(window)) {
        assert!(Instant::now() < end, "{what}, {:?}", app(window).status_info().message);
        std::thread::sleep(Duration::from_millis(5));
        window.frame();
    }
}

fn shows(window: &mut Window, view: SidebarView) {
    app(window).dispatch(AppAction::ShowSidebarView(view));
    for _ in 0..20 {
        window.frame();
    }
}

fn explorer_has(app: &mut HexApp, name: &str) -> bool {
    let panel = app.explorer_panel.expect("the Explorer");
    let has = |panel: &ExplorerPanel| {
        panel.workspace().visible_rows().iter().any(|row| row.path.as_deref().is_some_and(|path| path.ends_with(name)))
    };
    app.with_sidebar_ui(|ui| ui.get::<ExplorerPanel>(panel).is_some_and(has)).unwrap_or_default()
}

fn write(folder: &Path) {
    for name in NAMES {
        fs::write(folder.join(name), "# a sunflower\n").expect("a file");
    }
}

#[test]
fn a_file_with_any_name_that_comes_into_the_open_folder_is_listed() {
    let (mut window, folder) = with_a_file("names-come");
    let project = folder.join("project");
    shows(&mut window, SidebarView::Explorer);
    write(&project);
    let panel = app(&mut window).explorer_panel.expect("the Explorer");
    app(&mut window).with_sidebar_ui(|ui| ui.get_mut::<ExplorerPanel>(panel).map(|panel| drop(panel.check_changes_now())));
    until(&mut window, "the new files", |app| NAMES.iter().all(|name| explorer_has(app, name)));
    drop(window);
    let _ = fs::remove_dir_all(folder);
}

#[test]
fn every_list_takes_a_folder_and_files_with_any_name() {
    let (mut window, folder) = with_a_file("names-lists");
    let project = folder.join("Größe 日本語");
    fs::create_dir_all(project.join("Straße")).expect("a folder");
    fs::write(project.join("project.hor"), "").expect("a file");
    make(&project, &[("main", "first", &[("Café.md", "before\n"), ("Straße/日本語.md", "a sunflower\n")])]);
    write(&project);

    app(&mut window).open_folder(project.clone());
    shows(&mut window, SidebarView::Explorer);
    until(&mut window, "the files", |app| NAMES.iter().all(|name| explorer_has(app, name)));
    for name in NAMES {
        app(&mut window).open_file_at(project.join(name), None, None);
        window.frame();
        assert_eq!(app(&mut window).editor.active_path(), Some(project.join(name).as_path()));
    }

    // Quick open, by letters of the name.
    // Like the search below it only has files whose ending is known to be that of a text.
    for (typed, name) in [("café", NAMES[0]), ("straße", NAMES[1]), ("日本", NAMES[2])] {
        app(&mut window).dispatch(AppAction::OpenQuickOpen);
        window.frame();
        window.types(typed);
        until(&mut window, name, |app| app.nav_picker_rows().iter().any(|row| row == name));
        app(&mut window).dispatch(AppAction::OpenQuickOpen);
        window.frame();
    }

    // The search in all files.
    app(&mut window).dispatch(AppAction::OpenFindInFiles);
    window.frame();
    let search = app(&mut window).search_panel.expect("the search");
    app(&mut window)
        .with_sidebar_ui(|ui| ui.get_mut::<SearchPanel>(search).expect("the search").state_mut().set_query("sunflower"));
    app(&mut window).workspace_refresh_active_search();
    until(&mut window, "four hits", |app| {
        app.with_sidebar_ui(|ui| ui.get::<SearchPanel>(search).map(|panel| panel.state().results().len())).flatten() == Some(4)
    });

    // Git, whose own way of writing such names has numbers in it.
    shows(&mut window, SidebarView::SourceControl);
    let changed = |app: &HexApp| app.vcs.borrow().paths_in(&project, SectionKind::Changes, None);
    until(&mut window, "the changes", |app| NAMES.iter().all(|name| changed(app).iter().any(|path| path.ends_with(name))));
    for command in ["vcs.open_changes", "vcs.stage_all"] {
        assert!(app(&mut window).vcs_run_command(command));
        window.frame();
    }
    let staged = |app: &HexApp| app.vcs.borrow().paths_in(&project, SectionKind::Staged, None);
    until(&mut window, "all are staged", |app| NAMES.iter().all(|name| staged(app).iter().any(|path| path.ends_with(name))));

    // The files of the project below a scene.
    app(&mut window).dispatch(AppAction::RunCommand("shell.mode.engine".to_owned()));
    for _ in 0..60 {
        window.frame();
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(app(&mut window).engine_has_keys());
    drop(window);
    let _ = fs::remove_dir_all(folder);
}
