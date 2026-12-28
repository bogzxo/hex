//! The keyboard is where a person looks for it: in what was opened last, and after Escape in the text.

use std::fs;
use std::sync::Arc;

use horizon::ui::lists::TabStripView;
use horizon::ui::platform::{InjectableDialogs, PlatformDialogs};
use horizon_core::Rect;
use horizon_input::{InputEvent, Key};
use horizon_ui::commands::{KeyStroke, parse_chord};
use horizon_ui::log_view::LogView;

use crate::app::commands::CommandContext;
use crate::app::safety_tests::{ESCAPE, PLACES, go_to, text};
use crate::app::shortcut_tests::{LEAVE_ALONE, TEXT, app, begin_again, press, with_a_file};
use crate::app::typing_tests::Window;
use crate::bridge::{AppAction, BottomTab, SidebarView};
use crate::dock::{BOTTOM_ID, DockWorkbenchHost, SIDEBAR_ID};
use crate::editor::EditorTab;
use crate::settings::Settings;
use crate::test_parts::{Part, in_parts};

/// Types a letter and says whether the file in front has it.
fn typing_arrives(window: &mut Window) -> bool {
    window.0.push_input(InputEvent::Text("\u{e9}".to_owned()));
    window.frame();
    window.frame();
    text(window).is_some_and(|text| text.contains('\u{e9}'))
}

/// What a window looks like to the next command.
fn looks(window: &mut Window) -> String {
    let hex = app(window);
    let ctx = CommandContext { now_seconds: 0.0, ..hex.shell_command_context() };
    let shown = (hex.sidebar_visible, hex.bottom_visible, hex.sidebar_view, hex.bottom_tab);
    let tabs = hex.with_editor(|editor| editor.tab_summaries().iter().map(|tab| format!("{tab:?}")).collect::<Vec<_>>());
    hex.mount_active_editor();
    format!("{ctx:?} {shown:?} {tabs:?} {:?}", hex.settings.borrow())
}

/// Closes and switches back what a command has opened and switched, which takes a tenth of the time of another window.
/// `false` if something is left.
fn put_back(window: &mut Window, settings: &Settings, fresh: &str) -> bool {
    let hex = app(window);
    let is_main = |tab: &EditorTab| tab.path().is_some_and(|path| path.ends_with("main.rs"));
    let Some(main) = hex.editor.tabs().iter().position(is_main) else { return false };
    hex.select_tab(main);
    hex.with_editor(|editor| editor.close_others(false));
    hex.settings.borrow_mut().clone_from(settings);
    if !hex.sidebar_shows(SidebarView::Explorer) {
        hex.reveal_sidebar_view(SidebarView::Explorer);
    }
    if hex.bottom_visible || hex.bottom_tab != BottomTab::Terminal {
        hex.reveal_bottom_tab(BottomTab::Terminal);
        hex.dispatch(AppAction::ToggleBottomPanel);
    }
    window.frame();
    window.frame();
    if !app(window).shell_command_context().has_active_document || text(window).as_deref() != Some(TEXT) {
        return false;
    }
    begin_again(window);
    looks(window) == fresh
}

in_parts!(
    escape_leads_back_to_the_text_from_everything_a_command_opens,
    escape_after_commands,
    one two three four five six seven eight
);

fn escape_after_commands(part: Part) {
    let dialogs = Arc::new(InjectableDialogs::default());
    let _scope = PlatformDialogs::use_on_this_thread(dialogs);
    let (mut window, mut folder) = with_a_file("escape-commands");
    let commands = app(&mut window).commands.clone();
    let mut wrong = Vec::new();
    let mut left = 0;
    begin_again(&mut window);
    let mut fresh = looks(&mut window);
    let mut settings = app(&mut window).settings.borrow().clone();
    for (n, command) in commands.into_iter().enumerate() {
        let id = command.id;
        if !part.has(n) {
            continue;
        }
        // Escape is the shell's in a terminal, which is what the panel shows first, and with the last file closed there is no
        // text. Closing the saved tabs closes the only one, and so does closing the folder.
        let closes = ["file.close_tab", "documents.close_all", "documents.close_saved", "file.close_folder"];
        let none = [&closes[..], &["panel.terminal", "view.focus_panel"]].concat();
        if LEAVE_ALONE.iter().any(|start| id.starts_with(start)) || none.contains(&&*id) {
            continue;
        }
        begin_again(&mut window);
        app(&mut window).dispatch(command.action.clone());
        window.frame();
        window.frame();
        let mut presses = 0;
        while !app(&mut window).shell_command_context().editor_focused && presses < 3 {
            presses += 1;
            press(&mut window, ESCAPE);
        }
        left += usize::from(presses > 0);
        let arrives = typing_arrives(&mut window);
        if !arrives {
            let ctx = app(&mut window).shell_command_context();
            wrong.push(format!("{id} after {presses}: {ctx:?}"));
        } else if presses > 2 {
            wrong.push(format!("{id} takes {presses} times Escape"));
        }
        // The next command gets this window only if nothing is left of this one.
        press(&mut window, KeyStroke::new(Key::Z, true, false, false));
        if arrives && text(&mut window).as_deref() == Some(TEXT) {
            begin_again(&mut window);
        }
        if looks(&mut window) != fresh && !(arrives && put_back(&mut window, &settings, &fresh)) {
            println!("{id} gets the next command another window");
            let _ = fs::remove_dir_all(&folder);
            (window, folder) = with_a_file("escape-commands");
            begin_again(&mut window);
            fresh = looks(&mut window);
            settings = app(&mut window).settings.borrow().clone();
        }
    }
    let _ = fs::remove_dir_all(&folder);
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    assert!(left > 20 / part.of, "some take the keyboard, {left}");
}

in_parts!(a_file_that_is_opened_by_a_key_has_the_keyboard, files_opened_by_keys, one two three four);

fn files_opened_by_keys(part: Part) {
    let mut wrong = Vec::new();
    for (n, place) in PLACES.iter().enumerate() {
        // These are closed first.
        if ["rename", "settings"].contains(&place.name) {
            continue;
        }
        for (m, what) in ["new", "open", "again", "next tab", "line"].into_iter().enumerate() {
            if !part.has(n + m) {
                continue;
            }
            let (mut window, folder) = with_a_file("opened");
            let other = folder.join("project/other.rs");
            fs::write(&other, TEXT).expect("a file");
            let main = folder.join("project/main.rs");
            if what == "next tab" {
                app(&mut window).dispatch(AppAction::OpenFile(other.clone()));
                window.frame();
                app(&mut window).dispatch(AppAction::OpenFile(main.clone()));
                window.frame();
            }
            go_to(&mut window, &folder, place);
            if app(&mut window).shell_command_context().palette_open {
                press(&mut window, ESCAPE);
            }
            app(&mut window).dispatch(match what {
                "new" => AppAction::NewFile,
                "open" => AppAction::OpenFile(other),
                "again" => AppAction::OpenFile(main),
                "next tab" => AppAction::NextTab,
                _ => AppAction::GoToLine(3),
            });
            window.frame();
            window.frame();
            if !typing_arrives(&mut window) {
                wrong.push(format!("{what} from {}", place.name));
            }
            drop(window);
            let _ = fs::remove_dir_all(&folder);
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn what_is_typed_after_opening_the_search_is_looked_for() {
    for action in [AppAction::FindInFile, AppAction::ReplaceInFile] {
        for from in ["text", "sidebar"] {
            let (mut window, folder) = with_a_file("search-typed");
            begin_again(&mut window);
            if from == "sidebar" {
                app(&mut window).dispatch(AppAction::ShowSidebarView(SidebarView::Explorer));
                window.frame();
                window.frame();
            }
            assert_eq!(keyboard(&mut window), from);
            app(&mut window).dispatch(action.clone());
            // The first letters come before the search was ever painted.
            window.0.push_input(InputEvent::Text("tw".to_owned()));
            window.frame();
            window.0.push_input(InputEvent::Text("o".to_owned()));
            window.frame();
            let query = app(&mut window).with_mounted_editor(|code| code.find_texts().0.to_owned());
            assert_eq!(query.as_deref(), Some("two"), "{action:?} from {from}");
            assert_eq!(text(&mut window).as_deref(), Some(TEXT));
            drop(window);
            let _ = fs::remove_dir_all(&folder);
        }
    }
}

/// Which panel has the keyboard, `text` when the text has it and `none` for a window or a box.
fn keyboard(window: &mut Window) -> String {
    let app = app(window);
    let pane = app.keyboard_pane();
    let text = app.shell_command_context().editor_focused;
    pane.unwrap_or_else(|| if text { "text" } else { "none" }.to_owned())
}

#[test]
fn a_panel_that_is_closed_or_only_brought_up_leaves_the_keyboard_with_the_text() {
    let dialogs = Arc::new(InjectableDialogs::default());
    let _scope = PlatformDialogs::use_on_this_thread(dialogs);
    // Who has the keyboard after a command ran once, twice and three times.
    let steps = [
        ("view.toggle_sidebar", ["text", "text", "text"]),
        ("view.toggle_bottom", ["bottom", "text", "bottom"]),
        ("view.explorer", ["sidebar", "text", "sidebar"]),
        ("view.search", ["sidebar", "text", "sidebar"]),
        ("view.vcs", ["sidebar", "text", "sidebar"]),
        ("view.tools", ["sidebar", "text", "sidebar"]),
        ("panel.problems", ["bottom", "bottom", "bottom"]),
        ("panel.output", ["bottom", "bottom", "bottom"]),
        ("view.maximize_panel", ["bottom", "bottom", "bottom"]),
        ("debug.show_console", ["bottom", "bottom", "bottom"]),
        ("vcs.refresh", ["text", "text", "text"]),
        ("dawn.zen", ["text", "text", "text"]),
        ("dawn.focus", ["text", "text", "text"]),
    ];
    let mut wrong = Vec::new();
    for (id, expected) in steps {
        let (mut window, folder) = with_a_file("panels");
        begin_again(&mut window);
        let commands = &app(&mut window).commands;
        let action = commands.iter().find(|command| command.id == id);
        let action = action.expect(id).action.clone();
        let mut had = Vec::new();
        for _ in expected {
            app(&mut window).dispatch(action.clone());
            window.frame();
            window.frame();
            had.push(keyboard(&mut window));
        }
        if had != expected {
            wrong.push(format!("{id} {had:?}"));
        }
        drop(window);
        let _ = fs::remove_dir_all(&folder);
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The text showed its caret while something was typed into the terminal, so there were two of them.
#[test]
fn a_caret_is_only_where_the_keyboard_is() {
    let dialogs = Arc::new(InjectableDialogs::default());
    let _scope = PlatformDialogs::use_on_this_thread(dialogs);
    let (mut window, folder) = with_a_file("one-caret");
    let drawn = |window: &mut Window| {
        window.frame();
        let host = app(window).workbench_host.expect("the workbench");
        let host = app(window).ui.get::<DockWorkbenchHost>(host).expect("the workbench");
        let has = |id: &&str| host.dock_host.has_pane_ui(id) && !host.dock_host.ensure_pane_ui(id).keyboard_elsewhere();
        let mut drawn: Vec<_> = [SIDEBAR_ID, BOTTOM_ID].into_iter().filter(has).collect();
        drawn.extend(host.read_center_ui(|ui| ui.keyboard_elsewhere()).filter(|away| !away).map(|_| "text"));
        drawn
    };
    assert_eq!(drawn(&mut window), ["text"]);
    let mut wrong = Vec::new();
    for place in PLACES {
        let expected: &[&str] = match place.name {
            "find" | "replace" => &["text"],
            "project search" | "project replace" | "name in the tree" => &[SIDEBAR_ID],
            "terminal" => &[BOTTOM_ID],
            // These are over the window.
            _ => &[],
        };
        go_to(&mut window, &folder, place);
        let there = drawn(&mut window);
        begin_again(&mut window);
        let after = drawn(&mut window);
        if there != expected || after != ["text"] {
            wrong.push(format!("{} {there:?}, then {after:?}", place.name));
        }
    }
    let _ = fs::remove_dir_all(&folder);
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The name of the tab of the bottom panel that is marked.
fn marked(window: &mut Window) -> String {
    let hex = app(window);
    let strip = hex.bottom_tabs.expect("the tabs");
    let at = hex.with_bottom_ui(|ui| ui.get_mut::<TabStripView>(strip).and_then(|view| view.strip.active())).flatten();
    BottomTab::ALL[at.expect("a tab")].label().to_owned()
}

/// Both used to say in the status bar how one does it.
#[test]
fn a_watch_and_a_patch_are_begun_in_the_debug_console() {
    let (mut window, _folder) = with_a_file("begun");
    begin_again(&mut window);
    for (command, begun) in [("debug.add_watch", ":watch a.b"), ("debug.patch_fault", ":patch a.b")] {
        app(&mut window).dispatch(AppAction::RunCommand(command.to_owned()));
        window.frame();
        if command == "debug.add_watch" {
            window.0.push_input(InputEvent::Text("a.b".to_owned()));
            window.frame();
        }
        let hex = app(&mut window);
        assert_eq!(hex.bottom_tab, BottomTab::DebugConsole);
        let console = hex.tools_state.panel_ids.console.expect("the console");
        let typed = hex.with_bottom_ui(|ui| ui.get::<LogView>(console).map(|log| log.typed().to_owned()));
        assert_eq!(typed.flatten().as_deref(), Some(begun));
    }
}

#[test]
fn the_debug_console_is_a_tab_and_takes_what_is_typed() {
    let (mut window, folder) = with_a_file("console");
    begin_again(&mut window);
    let code = text(&mut window);
    press(&mut window, parse_chord("Ctrl+Shift+Y").expect("a shortcut").first);
    window.frame();
    window.0.push_input(InputEvent::Text("1 + 1".to_owned()));
    window.frame();
    window.frame();
    assert_eq!(marked(&mut window), "Debug Console");
    let hex = app(&mut window);
    assert!(hex.bottom_visible && hex.bottom_tab == BottomTab::DebugConsole);
    let console = hex.tools_state.panel_ids.console.expect("the console");
    let typed = hex.with_bottom_ui(|ui| ui.get::<LogView>(console).map(|log| log.typed().to_owned()));
    assert_eq!(typed.flatten().as_deref(), Some("1 + 1"));
    assert_eq!(text(&mut window), code);

    // Nothing else is left beside the terminal, neither the console nor what covers the tabs. Without a shell, as the
    // terminal isn't what is looked at.
    let hex = app(&mut window);
    hex.terminal_with(|terminal| terminal.open_tab(None, None, false));
    for before in ["debug.show_console", "hidl.values"] {
        app(&mut window).dispatch(AppAction::RunCommand(before.to_owned()));
        window.frame();
        let hex = app(&mut window);
        let (terminal, ids) = (hex.terminal_panel.expect("the terminal"), hex.tools_state.panel_ids);
        assert!(!hex.with_bottom_ui(|ui| ui.is_visible(terminal)).expect("a panel"), "{before}");
        hex.terminal_reveal();
        window.frame();
        let pages = [terminal, ids.console.expect("the console"), ids.values.expect("the values")];
        let shown = app(&mut window).with_bottom_ui(|ui| pages.map(|page| ui.is_visible(page)));
        assert_eq!(shown, Some([true, false, false]), "{before}");
        assert_eq!(marked(&mut window), "Terminal", "{before}");
    }
    drop(window);
    let _ = fs::remove_dir_all(&folder);
}

/// How high the text and the panel at the bottom are, and how wide the files are beside them.
fn places(window: &mut Window) -> [f32; 3] {
    window.comes_to_rest();
    let hex = app(window);
    let host = hex.workbench_host.and_then(|id| hex.ui.get::<DockWorkbenchHost>(id)).expect("the workbench");
    let workspace = host.dock_host.workspace();
    let of = |pane: &str| {
        let groups = workspace.arranged_groups();
        groups.iter().find(|group| group.pane_ids.iter().any(|id| id == pane)).map_or(Rect::ZERO, |group| group.rect)
    };
    [host.center_rects().1.height, of(BOTTOM_ID).height, of(SIDEBAR_ID).width]
}

#[test]
fn a_maximized_panel_has_the_place_of_the_text_until_somebody_goes_there() {
    let (mut window, folder) = with_a_file("maximized");
    begin_again(&mut window);
    let run = |window: &mut Window, action: AppAction| {
        app(window).dispatch(action);
        window.frame();
    };
    let output = AppAction::ShowBottomTab(BottomTab::Output);
    run(&mut window, output.clone());
    let [text_before, panel_before, files] = places(&mut window);
    assert!(text_before > 100.0 && panel_before > 100.0 && files > 100.0, "{text_before} {panel_before} {files}");

    run(&mut window, AppAction::ToggleMaximizedPanel);
    let [no_text, panel, still_files] = places(&mut window);
    assert_eq!((no_text, still_files), (0.0, files));
    assert!(panel > text_before + panel_before, "{panel} of {text_before} and {panel_before}");
    assert_eq!(keyboard(&mut window), "bottom");
    run(&mut window, AppAction::ToggleMaximizedPanel);
    assert_eq!(places(&mut window), [text_before, panel_before, files]);

    // The button does the same, and what is typed after the click goes into the page both times. The output has
    // nothing that takes the keyboard, so this is the console.
    run(&mut window, AppAction::ShowBottomTab(BottomTab::DebugConsole));
    window.comes_to_rest();
    let page = app(&mut window).with_bottom_ui(|ui| ui.focused()).flatten().expect("the console has the keyboard");
    for is_large in [true, false] {
        let hex = app(&mut window);
        let button = hex.bottom_maximize.expect("the button");
        let at = hex.with_bottom_ui(|ui| ui.bounds(button)).flatten().expect("it is on show").center();
        window.click(at.x, at.y);
        assert_eq!(places(&mut window)[0] == 0.0, is_large, "the click reached the button");
        assert_eq!(keyboard(&mut window), "bottom");
        assert_eq!(app(&mut window).with_bottom_ui(|ui| ui.focused()), Some(Some(page)), "large {is_large}");
    }
    run(&mut window, output.clone());

    // A file that comes up is seen, and so is the text that somebody goes to.
    let main = folder.join("project").join("main.rs");
    for back in [AppAction::OpenFile(main), AppAction::ToggleBottomPanel] {
        run(&mut window, output.clone());
        run(&mut window, AppAction::ToggleMaximizedPanel);
        assert_eq!(places(&mut window)[0], 0.0, "{back:?}");
        run(&mut window, back.clone());
        assert!(places(&mut window)[0] >= text_before, "{back:?}");
    }
    // Closed while it was large, it comes back as high as it was before.
    run(&mut window, output.clone());
    assert_eq!(places(&mut window), [text_before, panel_before, files]);
    drop(window);
    let _ = fs::remove_dir_all(&folder);
}

#[test]
fn a_build_that_fails_takes_no_keyboard_from_the_text() {
    let (mut window, folder) = with_a_file("brought-up");
    for action in [
        AppAction::RevealBottomTab(BottomTab::Problems),
        AppAction::RevealBottomTab(BottomTab::Output),
        AppAction::RevealSidebarView(SidebarView::Tools),
        AppAction::RevealSidebarView(SidebarView::Tools),
    ] {
        app(&mut window).dispatch(action.clone());
        window.frame();
        window.frame();
        assert_eq!(keyboard(&mut window), "text", "{action:?}");
    }
    assert!(app(&mut window).sidebar_visible);
    assert!(app(&mut window).bottom_visible);
    assert!(typing_arrives(&mut window));
    drop(window);
    let _ = fs::remove_dir_all(&folder);
}

#[test]
fn a_folder_opened_with_the_left_side_closed_shows_its_files() {
    let (mut window, folder) = with_a_file("left-closed");
    let other = folder.join("other");
    fs::create_dir_all(&other).expect("a folder");
    fs::write(other.join("notes.md"), "words\n").expect("a file");
    for view in [SidebarView::Explorer, SidebarView::Tools] {
        let hex = app(&mut window);
        hex.open_folder(folder.join("project"));
        hex.dispatch(AppAction::RevealSidebarView(view));
        window.frame();
        app(&mut window).dispatch(AppAction::ToggleSidebar);
        window.frame();
        assert!(!app(&mut window).sidebar_visible);
        app(&mut window).open_folder(other.clone());
        window.frame();
        let hex = app(&mut window);
        assert!(hex.sidebar_visible && hex.sidebar_view == SidebarView::Explorer, "{view:?}");
        assert_eq!(hex.primary_root().as_deref(), Some(other.as_path()));
    }
    drop(window);
    let _ = fs::remove_dir_all(&folder);
}

#[test]
fn a_line_of_a_markdown_file_is_not_shown_behind_its_page() {
    let (mut window, folder) = with_a_file("line-of-a-page");
    let notes = folder.join("project").join("notes.md");
    let lines: Vec<_> = (1..=60).map(|line| format!("line {line}")).collect();
    fs::write(&notes, lines.join("\n\n")).expect("a file");
    app(&mut window).dispatch(AppAction::OpenFile(notes.clone()));
    window.comes_to_rest();
    assert!(app(&mut window).previews_covers_editor(), "a file that is only opened shows its page");

    app(&mut window).dispatch(AppAction::OpenFileAt { path: notes.clone(), line: 80, column: 2 });
    window.comes_to_rest();
    assert!(!app(&mut window).previews_covers_editor(), "a hit in it shows the line");
    assert_eq!(app(&mut window).read_active_editor(|_, code| code.caret_position().line), Some(80));

    app(&mut window).previews_run_command("preview.toggle");
    window.comes_to_rest();
    assert!(app(&mut window).previews_covers_editor());
    app(&mut window).dispatch(AppAction::GoToLine(41));
    window.comes_to_rest();
    assert!(!app(&mut window).previews_covers_editor(), "a line that was asked for shows as well");
    assert!(typing_arrives(&mut window));
    drop(window);
    let _ = fs::remove_dir_all(&folder);
}
