//! Replace All over files that aren't open. Undo can't bring them back, so each has a version in the Time Machine first.

use std::fs;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use crate::HexApp;
use crate::app::dawn_extras::{folder_of, kept_of};
use crate::app::shortcut_tests::{app, with_a_file};
use crate::app::typing_tests::Window;
use crate::bridge::AppAction;
use crate::search::SearchPanel;
use crate::tools::output::OutputChannelId;

fn until(window: &mut Window, what: &str, is: impl Fn(&mut HexApp) -> bool) {
    let end = Instant::now() + Duration::from_secs(30);
    while !is(app(window)) {
        assert!(Instant::now() < end, "{what}, {:?}", app(window).status_info().message);
        std::thread::sleep(Duration::from_millis(5));
        window.frame();
    }
}

fn hits(app: &mut HexApp) -> usize {
    let panel = app.search_panel.expect("the search");
    app.with_sidebar_ui(|ui| ui.get::<SearchPanel>(panel).map(|panel| panel.state().results().len())).flatten().unwrap_or(0)
}

/// Looks for `query` and answers the question of Replace All with yes, as soon as there are as many hits as there have to be.
fn replaces(window: &mut Window, query: &str, with: &str, count: usize) {
    app(window).dispatch(AppAction::OpenFindInFiles);
    window.frame();
    let search = app(window).search_panel.expect("the search");
    app(window).with_sidebar_ui(|ui| {
        let state = ui.get_mut::<SearchPanel>(search).expect("the search").state_mut();
        state.set_query(query);
        state.set_replace_text(with);
    });
    app(window).workspace_refresh_active_search();
    until(window, "the hits", |app| hits(app) == count);
    app(window).with_sidebar_ui(|ui| ui.get_mut::<SearchPanel>(search).expect("the search").answer_replace_all_with_yes());
    window.frame();
    until(window, "the files are written", |app| !app.nav_is_replacing() && app.status_info().message.starts_with("Replaced "));
}

fn utf16(text: &str) -> Vec<u8> {
    [0xFF, 0xFE].into_iter().chain(text.encode_utf16().flat_map(u16::to_le_bytes)).collect()
}

/// Text of more than one line with the word that is looked for twice in it, and the bytes of a file with it.
fn files() -> [(&'static str, Vec<u8>); 5] {
    [
        ("unix.txt", b"a sunflower\nand a sunflower\n".to_vec()),
        ("windows.txt", b"a sunflower\r\nand a sunflower\r\n".to_vec()),
        ("open_end.txt", b"a sunflower\r\nand a sunflower".to_vec()),
        ("marked.txt", "\u{FEFF}a sunflower\r\nStra\u{DF}e, a sunflower\r\n".as_bytes().to_vec()),
        ("wide.txt", utf16("a sunflower\r\n\u{65E5}\u{672C}, a sunflower\r\n")),
    ]
}

#[test]
fn a_closed_file_that_was_replaced_in_comes_back_from_the_time_machine_byte_by_byte() {
    let (mut window, folder) = with_a_file("replace-back");
    let written = files().map(|(name, bytes)| (folder.join("project").join(name), bytes));
    for (path, bytes) in &written {
        fs::write(path, bytes).expect("a file");
    }
    replaces(&mut window, "sunflower", "tulip", written.len() * 2);
    for (path, bytes) in &written {
        let now = fs::read(path).expect("the file");
        assert_ne!(&now, bytes, "{path:?} was replaced in");
        assert!(kept_of(path).len() == 1, "{path:?} has the version from before");
    }

    for (path, bytes) in &written {
        app(&mut window).open_file_at(path.clone(), None, None);
        window.frame();
        let before = kept_of(path).pop().expect("a version").file;
        app(&mut window).dawn_history_restore(&before);
        app(&mut window).dispatch(AppAction::RunCommand("file.save".to_owned()));
        until(&mut window, "the version from before is saved", |_| fs::read(path).is_ok_and(|now| now == *bytes));
    }
    drop(window);
    let _ = fs::remove_dir_all(folder);
}

#[test]
fn a_file_whose_version_cannot_be_kept_is_not_replaced_in_and_is_named() {
    let (mut window, folder) = with_a_file("replace-unkept");
    let [kept, unkept]: [PathBuf; 2] = ["kept.txt", "unkept.txt"].map(|name| folder.join("project").join(name));
    for path in [&kept, &unkept] {
        fs::write(path, "a sunflower\n").expect("a file");
    }
    // A file stands where the folder of its versions has to be.
    let versions = folder_of(&unkept).expect("a folder for data");
    fs::create_dir_all(versions.parent().expect("the history")).expect("the history");
    fs::write(&versions, "").expect("a file in the way");

    replaces(&mut window, "sunflower", "tulip", 2);
    assert_eq!(fs::read_to_string(&kept).expect("the file"), "a tulip\n");
    assert_eq!(fs::read_to_string(&unkept).expect("the file"), "a sunflower\n");
    let hex = app(&mut window);
    assert!(hex.status_info().message.contains("1 file not changed"), "{}", hex.status_info().message);
    let said = hex.tools.output.channel(&OutputChannelId::Tasks).map(|lines| lines.joined_text()).unwrap_or_default();
    assert!(said.contains("unkept.txt: Time Machine can't keep its previous version"), "{said}");
    drop(window);
    let _ = fs::remove_file(versions);
    let _ = fs::remove_dir_all(folder);
}
