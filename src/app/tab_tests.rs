//! Going from tab to tab with the keys, and the tree of files that goes along.

use std::fs;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use horizon::Typed;
use horizon_input::{InputEvent, Key, Modifiers};

use horizon_ui::commands::parse_chord;

use crate::app::shortcut_tests::{app, press, with_a_file};
use crate::app::typing_tests::Window;
use crate::bridge::AppAction;
use crate::dock::DockWorkbenchHost;
use crate::workspace::{ExplorerPanel, is_at_its_top};

/// `main.rs`, `one.rs`, `two.rs` and `deep/three.rs`, opened in this order.
fn with_four_files(name: &str) -> (Window, PathBuf) {
    let (mut window, folder) = with_a_file(name);
    let project = folder.join("project");
    fs::create_dir_all(project.join("deep")).expect("a folder");
    for file in ["one.rs", "two.rs", "deep/three.rs"] {
        fs::write(project.join(file), "fn a() {}\n").expect("a file");
        app(&mut window).open_file_at(project.join(file), None, None);
        window.frame();
    }
    window.frame();
    (window, folder)
}

fn front(window: &mut Window) -> String {
    let path = app(window).editor.active_path().expect("a file in front");
    path.file_name()
        .expect("a name")
        .to_string_lossy()
        .into_owned()
}

fn hold(window: &mut Window, control: bool, shift: bool) {
    window.0.push_input(InputEvent::Modifiers(Modifiers {
        control,
        shift,
        ..Modifiers::default()
    }));
    window.frame();
}

pub(super) fn tap(window: &mut Window, key: Key) {
    for down in [true, false] {
        window.0.push_input(InputEvent::Key {
            key,
            down,
            repeat: false,
        });
        window.frame();
    }
}

fn in_the_tree(window: &mut Window) -> Option<String> {
    let app = app(window);
    let panel = app.explorer_panel?;
    app.with_sidebar_ui(|ui| ui.get::<ExplorerPanel>(panel)?.selected_file_path())??
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
}

#[test]
fn control_tab_goes_through_the_tabs_in_the_order_of_use() {
    let (mut window, folder) = with_four_files("walk");
    // A short press goes to the file before, another one back.
    for expected in ["two.rs", "three.rs"] {
        hold(&mut window, true, false);
        tap(&mut window, Key::Tab);
        assert!(
            !app(&mut window).nav_picker_open(),
            "no list for a short press"
        );
        hold(&mut window, false, false);
        assert_eq!(front(&mut window), expected);
    }
    // While Control is down every press goes one further back, and nothing is opened on the way.
    hold(&mut window, true, false);
    tap(&mut window, Key::Tab);
    tap(&mut window, Key::Tab);
    assert_eq!(front(&mut window), "three.rs");
    std::thread::sleep(std::time::Duration::from_millis(160));
    window.frame();
    assert!(app(&mut window).nav_picker_open(), "the list is up");
    tap(&mut window, Key::Tab);
    // With Shift it goes the other way.
    hold(&mut window, true, true);
    tap(&mut window, Key::Tab);
    hold(&mut window, false, false);
    assert_eq!(front(&mut window), "one.rs");
    assert!(!app(&mut window).nav_picker_open());
    // The text has the keyboard again.
    window.types("x");
    assert!(window.text().starts_with('x'), "{}", window.text());

    // Shift+Control+Tab starts at the file used longest ago, and goes round.
    hold(&mut window, true, true);
    tap(&mut window, Key::Tab);
    hold(&mut window, false, false);
    assert_eq!(front(&mut window), "main.rs");
    // Escape leaves everything as it was.
    hold(&mut window, true, false);
    tap(&mut window, Key::Tab);
    tap(&mut window, Key::Escape);
    hold(&mut window, false, false);
    assert_eq!(front(&mut window), "main.rs");

    // From the palette no key is held: the list waits, and takes letters.
    app(&mut window).dispatch(AppAction::RunCommand("go.recent_tab".to_owned()));
    window.frame();
    assert!(app(&mut window).nav_picker_open());
    let app_ = app(&mut window);
    let roots = app_.nav_roots();
    let rows = app_.nav_tab_rows("", &roots);
    let details: Vec<&str> = rows.iter().map(|row| row.detail.as_str()).collect();
    assert_eq!(
        details,
        ["", "not saved", "deep", ""],
        "only what was changed is not saved"
    );
    app_.mount_active_editor();
    window.types("thr");
    tap(&mut window, Key::Enter);
    window.frame();
    assert_eq!(front(&mut window), "three.rs");

    // The commands for the strip still go by the strip.
    app(&mut window).dispatch(AppAction::PrevTab);
    assert_eq!(front(&mut window), "two.rs");
    // A closed tab leaves the one that was used before it.
    app(&mut window).dispatch(AppAction::CloseActiveTab);
    window.frame();
    assert_eq!(front(&mut window), "three.rs");
    let _ = fs::remove_dir_all(&folder);
}

#[test]
fn the_palette_changes_between_light_and_dark() {
    let (mut window, folder) = with_a_file("modes");
    let mut title = |mode: &str| {
        app(&mut window).dispatch(AppAction::ToggleCommandPalette);
        window.frame();
        window.types(&format!("theme mode {mode}"));
        tap(&mut window, Key::Enter);
        window.frame();
        app(&mut window).theme.title().to_owned()
    };
    let (light, dark) = (title("light"), title("dark"));
    assert_eq!(
        (light.as_str(), dark.as_str()),
        ("Solstice Day", "Solstice")
    );
    let _ = fs::remove_dir_all(&folder);
}

#[test]
fn the_tree_shows_the_file_in_front() {
    let (mut window, folder) = with_four_files("follow");
    assert_eq!(in_the_tree(&mut window).as_deref(), Some("three.rs"));
    let app_ = app(&mut window);
    let panel = app_.explorer_panel.expect("the tree");
    let is_at_top = app_.with_sidebar_ui(|ui| {
        let bounds = ui.bounds(panel)?;
        ui.get::<ExplorerPanel>(panel).map(|tree| is_at_its_top(tree, bounds))
    });
    assert_eq!(is_at_top.flatten(), Some(true), "all of it fits, so it does not move");
    hold(&mut window, true, false);
    tap(&mut window, Key::Tab);
    hold(&mut window, false, false);
    window.frame();
    assert_eq!(in_the_tree(&mut window).as_deref(), Some("two.rs"));
    window.types("y");
    assert!(
        window.text().starts_with('y'),
        "the text keeps the keyboard"
    );

    // Hidden, it is not opened, and is right when it comes back.
    app(&mut window).dispatch(AppAction::ToggleSidebar);
    app(&mut window).dispatch(AppAction::PrevTab);
    window.frame();
    assert!(!app(&mut window).sidebar_visible);
    app(&mut window).dispatch(AppAction::ToggleSidebar);
    window.frame();
    window.frame();
    assert_eq!(in_the_tree(&mut window).as_deref(), Some("one.rs"));

    // Whoever turned it off keeps the tree where it is.
    let app_ = app(&mut window);
    app_.settings.borrow_mut().explorer_auto_reveal = false;
    app_.dispatch(AppAction::NextTab);
    window.frame();
    window.frame();
    assert_eq!(in_the_tree(&mut window).as_deref(), Some("one.rs"));
    let _ = fs::remove_dir_all(&folder);
}

/// The line the caret is in.
fn line(window: &mut Window) -> usize {
    let app = app(window);
    let line = app.with_editor(|ed| ed.active_tab().map(|tab| tab.caret().line));
    app.mount_active_editor();
    line.expect("a file in front")
}

#[test]
fn the_symbols_of_a_file_open_where_the_caret_is_and_go_along() {
    let (mut window, folder) = with_a_file("symbols");
    let script = folder.join("project/walker.hor");
    let source = "behaviour Walker(speed: f32 = 1) {\n    on ready {\n        let hidden = 1;\n    }\n\n    func stop() {\n        let gone = 2;\n    }\n}\n";
    fs::write(&script, source).expect("a file");
    app(&mut window).open_file_at(script, Some(6), Some(8));
    window.frame();
    window.frame();
    let before = line(&mut window);
    assert_eq!(before, 6);

    let stroke = parse_chord("Ctrl+Shift+.").expect("a shortcut").first;
    press(&mut window, stroke);
    window.frame();
    assert!(app(&mut window).nav_picker_open());
    assert_eq!(line(&mut window), before, "opening it moves nothing");
    let app_ = app(&mut window);
    let roots = app_.nav_roots();
    let (rows, hint) = app_.nav_outline_rows("", &roots);
    let names: Vec<&str> = rows.iter().map(|row| row.text.trim()).collect();
    assert_eq!(names, ["Walker", "speed", "on ready", "stop"]);
    assert_eq!(hint, "4 symbols in this file");

    // The light is on `stop`, so one row up is the event.
    tap(&mut window, Key::Up);
    assert_eq!(line(&mut window), 1, "the text goes along");
    tap(&mut window, Key::Escape);
    window.frame();
    assert_eq!(line(&mut window), before, "and back");

    press(&mut window, stroke);
    window.types("spe");
    tap(&mut window, Key::Enter);
    window.frame();
    assert!(!app(&mut window).nav_picker_open());
    assert_eq!(line(&mut window), 0);
    let _ = fs::remove_dir_all(&folder);
}

#[test]
fn a_symbol_stays_chosen_when_the_folder_is_read_meanwhile() {
    let (mut window, folder) = with_a_file("symbols-meanwhile");
    let file = folder.join("project/four.rs");
    fs::write(&file, "fn a() {}\nfn b() {}\nfn c() {}\nfn d() {}\n").expect("a file");
    app(&mut window).open_file_at(file, Some(3), Some(0));
    window.frame();
    window.frame();
    let _reading = app(&mut window).nav_read_files_slowly();
    app(&mut window).dispatch(AppAction::OpenGoToSymbol);
    window.frame();
    window.frame();
    assert!(!app(&mut window).nav_files_read());

    // In the same frame as the key, and in one without a key.
    app(&mut window).nav_files_are_ready();
    tap(&mut window, Key::Up);
    assert!(app(&mut window).nav_files_read());
    assert_eq!(line(&mut window), 2, "the key counts");
    tap(&mut window, Key::Up);
    app(&mut window).nav_files_are_ready();
    window.frame();
    assert_eq!(line(&mut window), 1, "nothing goes back");
    tap(&mut window, Key::Enter);
    window.frame();
    assert!(!app(&mut window).nav_picker_open());
    assert_eq!(line(&mut window), 1);
    let _ = fs::remove_dir_all(&folder);
}

#[test]
fn looking_at_symbols_and_leaving_puts_the_text_back_as_it_was() {
    let (mut window, folder) = with_a_file("looking");
    let long = folder.join("project/long.rs");
    let source: String = (0..400).map(|n| format!("fn f{n}() {{}}\n")).collect();
    fs::write(&long, source).expect("a file");
    app(&mut window).open_file_at(long, Some(200), Some(3));
    window.frame();
    window.frame();
    fn place(window: &mut Window) -> (f32, f32) {
        let app = app(window);
        let found = app.with_editor(|ed| {
            let code = ed.active_widget_mut()?;
            let height = code.effective_line_height(&horizon_graphics::Font::mono());
            let top = code.scroll_offset().y;
            Some((top, code.document().caret().line as f32 * height - top))
        });
        app.mount_active_editor();
        found.expect("a file in front")
    }
    let (before, _) = place(&mut window);
    assert!(before > 0.0);

    app(&mut window).dispatch(AppAction::OpenGoToSymbol);
    window.frame();
    window.types("f150");
    window.frame();
    window.frame();
    let card = app(&mut window).nav_picker_bounds().expect("a list");
    let (_, caret) = place(&mut window);
    assert!(
        caret > card.height * 0.8,
        "{caret} is behind the list, {card:?}"
    );
    tap(&mut window, Key::Escape);
    window.frame();
    window.frame();
    assert_eq!(line(&mut window), 200);
    assert_eq!(place(&mut window).0, before);
    let _ = fs::remove_dir_all(&folder);
}

#[test]
fn the_outline_is_used_with_the_keys_alone() {
    let (mut window, folder) = with_a_file("outline");
    let file = folder.join("project/names.rs");
    fs::write(
        &file,
        "fn one() {}\nfn two() {}\nfn three() {}\nfn four() {}\n",
    )
    .expect("a file");
    app(&mut window).open_file_at(file, None, None);
    window.frame();
    window.frame();
    let text = window.text();

    let stroke = parse_chord("Ctrl+Shift+O").expect("a shortcut").first;
    press(&mut window, stroke);
    window.frame();
    window.types("t");
    // `two`, and the one under it.
    window.frame();
    tap(&mut window, Key::Down);
    tap(&mut window, Key::Enter);
    window.frame();
    assert_eq!(line(&mut window), 2);
    assert_eq!(window.text(), text, "nothing was typed into the file");
    window.types("y");
    assert_ne!(window.text(), text, "the file has the keyboard");
    let text = window.text();

    // Opened again, Escape takes the name out and then gives the keyboard back.
    app(&mut window).dispatch(AppAction::RunCommand("dawn.outline".to_owned()));
    window.frame();
    app(&mut window).dispatch(AppAction::RunCommand("dawn.outline".to_owned()));
    window.frame();
    tap(&mut window, Key::Escape);
    tap(&mut window, Key::Escape);
    window.types("x");
    assert_ne!(window.text(), text, "the file has the keyboard again");
    let _ = fs::remove_dir_all(&folder);
}

/// Types `keys` as fast as they can come: all in one frame, or each in its own. `\n` is Enter.
fn at_once(window: &mut Window, keys: &str, one_frame: bool) {
    for c in keys.chars() {
        let mut text = [0; 4];
        for down in [true, false] {
            window.0.push_typed(Typed::Key {
                key: if c == '\n' { Key::Enter } else { Key::Unknown },
                down,
                repeat: false,
                text: (down && c != '\n').then(|| &*c.encode_utf8(&mut text)),
            });
        }
        if !one_frame {
            window.frame();
        }
    }
}

/// Frames until this has happened, and some more in which nothing else may. The checks behind it say what is missing.
fn settles(window: &mut Window, has_happened: impl Fn(&mut Window) -> bool) {
    let until = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while !has_happened(window) && std::time::Instant::now() < until {
        std::thread::sleep(std::time::Duration::from_millis(1));
        window.frame();
    }
    for _ in 0..10 {
        window.frame();
    }
}

fn no_box_is_open(window: &mut Window) -> bool {
    !app(window).nav_picker_open() && !app(window).shell_command_palette_open()
}

#[test]
fn what_is_typed_right_after_enter_goes_where_the_box_led() {
    for one_frame in [false, true] {
        // The box, what is typed into it, the file and the line it leads to.
        let boxes = [
            (AppAction::OpenQuickOpen, "two\n", "two.rs", 0),
            (AppAction::OpenQuickOpen, "three:2\n", "three.rs", 1),
            (AppAction::OpenGoToSymbol, "bee\n", "main.rs", 6),
            (AppAction::OpenGoToLine, "3\n", "main.rs", 2),
            (AppAction::GoToAll, "bee\n", "main.rs", 6),
            (AppAction::ToggleCommandPalette, "Next Tab\n", "one.rs", 0),
        ];
        let (mut window, folder) = with_four_files(&format!("enter-{one_frame}"));
        let main = folder.join("project/main.rs");
        app(&mut window).open_file_at(main.clone(), None, None);
        window.frame();
        let with_symbol = format!("{}\nfn bee() {{}}\n", window.text());
        for (open, asked, file, to) in boxes {
            app(&mut window).open_file_at(main.clone(), Some(4), Some(0));
            window.frame();
            app(&mut window).with_mounted_editor(|code| code.set_text(&with_symbol));
            window.frame();

            app(&mut window).dispatch(open);
            window.frame();
            at_once(&mut window, &format!("{asked}zq"), one_frame);
            settles(&mut window, |window| no_box_is_open(window) && window.text().contains("zq"));
            let what = format!("{asked:?}, in one frame: {one_frame}");
            assert!(!app(&mut window).nav_picker_open(), "{what}");
            assert!(!app(&mut window).shell_command_palette_open(), "{what}");
            assert_eq!(front(&mut window), file, "{what}");
            assert_eq!(line(&mut window), to, "{what}");
            let text = window.text();
            let typed = text.lines().nth(to).expect("the line");
            assert!(typed.contains("zq"), "{what}: {text}");
        }
        let _ = fs::remove_dir_all(&folder);
    }
}

/// The shortcut, the name, `Enter` and the new text of a quick hand, all while one frame took long.
#[test]
fn a_shortcut_and_all_that_follows_it_can_come_in_one_frame() {
    let (mut window, folder) = with_four_files("one-long-frame");
    let before = window.text();
    let mac = cfg!(target_os = "macos");
    for held in [true, false] {
        window.0.push_input(InputEvent::Modifiers(Modifiers {
            control: held && !mac,
            super_key: held && mac,
            ..Modifiers::default()
        }));
        if held {
            for down in [true, false] {
                window.0.push_input(InputEvent::key(Key::P, down));
            }
        }
    }
    at_once(&mut window, "two\nzq", true);
    settles(&mut window, |window| no_box_is_open(window) && window.text().contains("zq"));
    assert!(!app(&mut window).nav_picker_open());
    assert_eq!(front(&mut window), "two.rs");
    assert!(window.text().starts_with("zq"), "{}", window.text());
    app(&mut window).select_tab(3);
    window.frame();
    assert_eq!(window.text(), before);
    let _ = fs::remove_dir_all(&folder);
}

#[test]
fn a_line_after_the_name_counts_while_the_folder_is_still_read() {
    let (mut window, folder) = with_four_files("slow-folder");
    let _reading = app(&mut window).nav_read_files_slowly();
    app(&mut window).dispatch(AppAction::OpenQuickOpen);
    window.frame();
    at_once(&mut window, "three:2:1\nzq", false);
    settles(&mut window, |window| no_box_is_open(window) && window.text().contains("zq"));
    assert_eq!(front(&mut window), "three.rs");
    assert_eq!(window.text(), "fn a() {}\nzq");
    let _ = fs::remove_dir_all(&folder);
}

#[test]
fn declarations_are_listed_before_all_are_read_and_enter_waits_for_all() {
    let (mut window, folder) = with_four_files("slow-declarations");
    let project = folder.join("project");
    // What a file that is open declares comes from its tab.
    for file in ["closed.rs", "other.rs"] {
        fs::write(project.join(file), "\n").expect("a file");
    }
    app(&mut window).dispatch(AppAction::OpenQuickOpen);
    let until = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while !app(&mut window).nav_files_read() {
        assert!(std::time::Instant::now() < until, "the files are not read");
        std::thread::sleep(std::time::Duration::from_millis(5));
        window.frame();
    }
    let declared = |name: &str, file: &str| crate::search::SymbolEntry {
        name: name.to_owned(),
        container: String::new(),
        kind: crate::search::SymbolKind::Function,
        path: project.join(file),
        relative: file.to_owned(),
        line: 0,
        column: 3,
    };
    let give = app(&mut window).nav_give_symbols();
    let part = vec![declared("read_all_of_it", "closed.rs")];
    give.send(Some(part)).expect("a list that waits");
    at_once(&mut window, "#read", false);
    while app(&mut window).nav_listed() != [project.join("closed.rs")] {
        assert!(
            std::time::Instant::now() < until,
            "the first part is not listed: {:?}",
            app(&mut window).nav_picker_hint()
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
        window.frame();
    }

    // What fits better is in the last part.
    at_once(&mut window, "\nzq", false);
    std::thread::sleep(std::time::Duration::from_millis(100));
    window.frame();
    assert!(app(&mut window).nav_picker_open());
    let part = vec![declared("read", "other.rs")];
    give.send(Some(part)).expect("a list that waits");
    give.send(None).expect("a list that waits");
    settles(&mut window, no_box_is_open);
    assert!(!app(&mut window).nav_picker_open());
    assert_eq!(front(&mut window), "other.rs");
    let _ = fs::remove_dir_all(&folder);
}

#[test]
fn enter_never_takes_a_file_from_the_list_of_something_else() {
    let (mut window, folder) = with_four_files("slow-list");
    let hint = |window: &mut Window| app(window).nav_picker_hint().unwrap_or_default();
    for found in [true, false] {
        app(&mut window).select_tab(0);
        window.frame();
        app(&mut window).dispatch(AppAction::OpenQuickOpen);
        window.frame();
        at_once(&mut window, "one", false);
        settles(&mut window, |window| {
            app(window).nav_listed().first().is_some_and(|path| path.ends_with("one.rs"))
        });
        // The rows are those of `one`, and those of `two` do not come.
        app(&mut window).nav_picker_type("two");
        app(&mut window).nav_hold_the_list_back(true);
        at_once(&mut window, "\nzq", false);
        // It says so only after a moment, since most lists are there at once.
        settles(&mut window, |window| hint(window).starts_with("Still searching"));
        assert!(app(&mut window).nav_picker_open());
        assert_eq!(front(&mut window), "main.rs");
        assert!(hint(&mut window).starts_with("Still searching"), "{}", hint(&mut window));
        if found {
            app(&mut window).nav_hold_the_list_back(false);
        } else {
            tap(&mut window, Key::Escape);
        }
        settles(&mut window, no_box_is_open);
        assert!(!app(&mut window).nav_picker_open(), "found: {found}");
        assert_eq!(front(&mut window), if found { "two.rs" } else { "main.rs" });
        assert_eq!(window.text().starts_with("zq"), found, "{}", window.text());
    }
    let _ = fs::remove_dir_all(&folder);
}

/// What the taskbar and Alt+Tab show, so that several windows can be told apart.
#[test]
fn the_window_is_named_after_its_file_and_its_folder() {
    let (mut window, folder) = with_a_file("title");
    assert_eq!(app(&mut window).chrome_window_title(), "main.rs - project - HexRS");
    window.types("x");
    window.frame();
    assert_eq!(app(&mut window).chrome_window_title(), "● main.rs - project - HexRS");
    tap(&mut window, Key::Backspace);
    let hex = app(&mut window);
    hex.with_editor(|editor| editor.close_all(false));
    window.frame();
    assert_eq!(app(&mut window).chrome_window_title(), "project - HexRS");
    let _ = fs::remove_dir_all(&folder);
}

/// The names in the row of tabs, with a star behind those that aren't saved.
pub(super) fn names(window: &mut Window) -> Vec<String> {
    let app = app(window);
    let host = app.workbench_host.expect("the row of tabs");
    let row = app.ui.get_mut::<DockWorkbenchHost>(host).expect("the row of tabs").center_tabs_mut().expect("the row");
    row.strip.tabs().iter().map(|tab| format!("{}{}", tab.label, if tab.unsaved { " *" } else { "" })).collect()
}

fn until_named(window: &mut Window, wanted: &[&str]) {
    let end = Instant::now() + Duration::from_secs(20);
    while names(window) != wanted {
        assert!(Instant::now() < end, "{:?} instead of {wanted:?}", names(window));
        window.frame();
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Another program deletes a file that is open here, and either it or Hex brings it back.
#[test]
fn a_tab_says_that_its_file_was_deleted() {
    let (mut window, folder) = with_a_file("deleted-tab");
    let file = folder.join("project/main.rs");
    let text = fs::read_to_string(&file).expect("the file");
    until_named(&mut window, &["main.rs"]);
    fs::remove_file(&file).expect("deleted");
    until_named(&mut window, &["main.rs (deleted)"]);
    fs::write(&file, &text).expect("back again");
    until_named(&mut window, &["main.rs"]);

    fs::remove_file(&file).expect("deleted");
    until_named(&mut window, &["main.rs (deleted)"]);
    window.types("x");
    until_named(&mut window, &["main.rs (deleted) *"]);
    press(&mut window, parse_chord("Ctrl+S").expect("a shortcut").first);
    until_named(&mut window, &["main.rs"]);
    assert_eq!(fs::read_to_string(&file).expect("saved").len(), text.len() + 1);
    let _ = fs::remove_dir_all(&folder);
}
