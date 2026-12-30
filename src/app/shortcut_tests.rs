//! Every shortcut that stands in a menu, in the palette or in the settings starts its command.

use std::fs;
use std::path::Path;
use std::sync::Arc;

use horizon::GameEngine;
use horizon::ui::platform::{InjectableDialogs, PlatformDialogs};
use horizon_input::{InputEvent, Key, Modifiers};
use horizon_text::TextPosition;
use horizon_ui::Action;
use horizon_ui::commands::{KeyChord, KeyStroke, MenuModel, parse_chord};
use horizon_ui::editor_services::CompletionItem;
use horizon_ui::menus::MenuBar;

use crate::HexApp;
use crate::app::args::LaunchOptions;
use crate::app::commands::{
    CommandContext, CommandOutcome, CommandRouter, is_command_available, is_same_command, resolve_command_action,
};
use crate::app::tools::sessions::CompletionSession;
use crate::app::typing_tests::Window;
use crate::bridge::AppAction;
use crate::palette::find_commands;
use crate::settings::{VISUAL_STUDIO_EXTRAS, VISUAL_STUDIO_LAYER};

/// Several lines, so that a key which moves, indents or removes something shows it.
pub(super) const TEXT: &str = "fn main() {\n    one(1);\n    two(2);\n    three(3);\n}\n";

/// A window with a file open and the keyboard in it.
pub(super) fn with_a_file(name: &str) -> (Window, std::path::PathBuf) {
    with_a_file_in(name, |_, _| ())
}

/// The same, after `prepares` has changed Hex or its folder before the first frame.
pub(super) fn with_a_file_in(name: &str, prepares: impl FnOnce(&mut HexApp, &Path)) -> (Window, std::path::PathBuf) {
    let folder = std::env::temp_dir().join(format!("hex-keys-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&folder);
    let project = folder.join("project");
    fs::create_dir_all(&project).expect("a temporary folder");
    let file = project.join("main.rs");
    fs::write(&file, TEXT).expect("a file");
    let mut app = HexApp::new(LaunchOptions::default());
    app.test_data_dir = Some(folder.join("data"));
    prepares(&mut app, &folder);
    let mut window = Window(GameEngine::new(Default::default()));
    window.0.set_scene(app);
    window.frame();
    let app = window.0.top_scene_mut::<HexApp>().expect("the app");
    app.open_folder(project);
    app.open_file_at(file, None, None);
    // What the computer has for Rust is looked for in the background, and without it a line comes above the text whenever
    // the search ends, under the pointer of the test.
    app.guidance_found(Path::new("main.rs"), true);
    // The side bar slides in, and what stands beside it is only then where a test finds it.
    window.comes_to_rest();
    window.click(800.0, 300.0);
    (window, folder)
}

pub(super) fn app(window: &mut Window) -> &mut HexApp {
    window.0.top_scene_mut::<HexApp>().expect("the app")
}

/// Presses a stroke like a person on this system does.
pub(super) fn press(window: &mut Window, stroke: KeyStroke) {
    // macOS keeps these three with Command for itself.
    let control = matches!(stroke.key, Key::Space | Key::Tab | Key::GraveAccent);
    let mac = cfg!(target_os = "macos") && !control;
    window.0.push_input(InputEvent::Modifiers(Modifiers {
        control: stroke.control && !mac || stroke.raw_control,
        super_key: stroke.control && mac,
        shift: stroke.shift,
        alt: stroke.alt,
    }));
    for down in [true, false] {
        window.0.push_input(InputEvent::Key {
            key: stroke.key,
            down,
            repeat: false,
        });
        window.frame();
    }
    window
        .0
        .push_input(InputEvent::Modifiers(Modifiers::default()));
    window.frame();
}

/// Keys that something else than the table of shortcuts takes here, and why.
const TAKEN_ELSEWHERE: &[(&str, &str)] = &[
    ("edit.undo", "the text with the keyboard undoes itself"),
    ("edit.redo", "the text with the keyboard redoes itself"),
    ("edit.cut", "the text with the keyboard cuts by itself"),
    ("edit.copy", "the text with the keyboard copies by itself"),
    ("edit.paste", "the text with the keyboard pastes by itself"),
    ("edit.collapse_carets", "the text closes its list first"),
    ("preview.toggle", "F7 is the preview only in Markdown"),
    ("dusk.toggle", "Dusk takes it before the terminal can"),
    ("dusk.page", "Dusk takes it, and only while it is open"),
];

const IN_THE_EDITOR: CommandContext = CommandContext {
    has_active_document: true,
    has_folder: true,
    editor_focused: true,
    modal_open: false,
    palette_open: false,
    popup_open: false,
    terminal_focused: false,
    find_bar_focused: false,
    text_focused: false,
    is_debugging: false,
    game_running: false,
    engine_active: false,
    notebook_active: false,
    sql_active: false,
    designer_active: false,
    ai_editing: false,
    has_results: false,
    macro_ready: false,
    now_seconds: 0.0,
};

/// The places the keyboard can be in, beside a file that is edited.
fn elsewhere() -> [CommandContext; 9] {
    let base = IN_THE_EDITOR;
    [
        CommandContext {
            is_debugging: true,
            ..base
        },
        CommandContext {
            engine_active: true,
            editor_focused: false,
            ..base
        },
        CommandContext {
            notebook_active: true,
            ..base
        },
        CommandContext {
            sql_active: true,
            ..base
        },
        CommandContext {
            designer_active: true,
            ..base
        },
        CommandContext {
            ai_editing: true,
            ..base
        },
        CommandContext {
            has_results: true,
            ..base
        },
        CommandContext {
            macro_ready: true,
            ..base
        },
        CommandContext {
            editor_focused: false,
            ..base
        },
    ]
}

/// What the keys start in one of those places.
fn started_in(app: &HexApp, ctx: CommandContext, chord: KeyChord) -> Option<AppAction> {
    let (keys, mut router) = (app.keybindings.borrow(), CommandRouter::default());
    let can_pick = |id: &str| is_command_available(ctx, id);
    let strokes = [Some(chord.first), chord.second];
    strokes.into_iter().flatten().find_map(|stroke| {
        match router.handle_stroke(stroke, &keys, &app.commands, ctx, &can_pick) {
            CommandOutcome::Action(action) => Some(action),
            _ => None,
        }
    })
}

/// Waits until the list to choose from shows what was typed and has got every key. Enter waits for the list, and so does all that
/// is typed after it. On a busy machine the next strokes would come with it otherwise, and go to the file that Enter has opened.
pub(super) fn list_answers(window: &mut Window) {
    let end = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while app(window).nav_list_due() || !app(window).typed_ahead.is_empty() {
        assert!(std::time::Instant::now() < end, "the list doesn't answer");
        std::thread::sleep(std::time::Duration::from_millis(1));
        window.frame();
    }
}

/// The text and what is selected in it, with the caret in the middle of a word in the middle.
pub(super) fn begin_again(window: &mut Window) {
    let ctx = app(window).shell_command_context();
    if !ctx.editor_focused || ctx.popup_open || ctx.palette_open {
        for _ in 0..2 {
            press(window, KeyStroke::new(Key::Escape, false, false, false));
        }
        app(window).focus_editor_slot();
        window.frame();
        if !app(window).shell_command_context().editor_focused {
            window.click(800.0, 300.0);
        }
        let ctx = app(window).shell_command_context();
        assert!(ctx.editor_focused, "{ctx:?}");
    }
    let set = app(window).with_mounted_editor(|code| {
        if code.document().text() != TEXT {
            code.document_mut().set_text(TEXT.to_owned());
        }
        code.document_mut().move_to(TextPosition::new(2, 5), false);
    });
    assert!(set.is_some(), "the file is shown");
}

fn text_and_caret(window: &mut Window) -> Option<(String, TextPosition, TextPosition, bool)> {
    app(window).with_mounted_editor(|code| {
        let at = code.document();
        (at.text(), at.anchor(), at.caret(), code.tab_moves_focus())
    })
}

/// Presses the written keys and says what they start instead of `wanted`, or what the editor makes of
/// them besides. The command itself does not run here, so nothing in the text may change.
fn try_keys(window: &mut Window, written: &str, wanted: &AppAction) -> Result<(), String> {
    let chord = parse_chord(written).ok_or("nobody can press them")?;
    begin_again(window);
    let before = text_and_caret(window);
    press(window, chord.first);
    if let Some(second) = chord.second {
        press(window, second);
    }
    let after = text_and_caret(window);
    let app = app(window);
    let heard = std::mem::take(app.shell_state.heard.as_mut().expect("listening"));
    if heard == [wanted.clone()] {
        return if after == before {
            Ok(())
        } else {
            Err(format!("the editor takes them too and leaves {after:?}"))
        };
    }
    // What starts nowhere but in a mode is not expected here. What the table gives to the plain editor is.
    let starts = |ctx| started_in(app, ctx, chord).as_ref() == Some(wanted);
    let only_in_a_mode = !starts(IN_THE_EDITOR) && elsewhere().into_iter().any(starts);
    if only_in_a_mode {
        Ok(())
    } else {
        Err(format!("they start {heard:?}"))
    }
}

/// Keys as Hex writes them, from the way that a Mac's menu says them. All others stay as they are.
fn as_written(shown: &str) -> String {
    const HELD: [(char, &str); 4] = [('⌃', "RawCtrl+"), ('⌥', "Alt+"), ('⇧', "Shift+"), ('⌘', "Ctrl+")];
    const NAMED: [(&str, &str); 13] = [
        ("↩", "Enter"), ("⌫", "Backspace"), ("⌦", "Delete"), ("⎋", "Escape"), ("⇥", "Tab"), ("←", "Left"), ("→", "Right"),
        ("↑", "Up"), ("↓", "Down"), ("⇞", "PageUp"), ("⇟", "PageDown"), ("↖", "Home"), ("↘", "End"),
    ];
    let stroke = |stroke: &str| {
        let key = stroke.trim_start_matches(HELD.map(|(sign, _)| sign));
        let held: String = HELD.iter().filter(|(sign, _)| stroke[..stroke.len() - key.len()].contains(*sign)).map(|(_, name)| *name).collect();
        held + NAMED.iter().find(|(sign, _)| *sign == key).map_or(key, |(_, name)| name)
    };
    shown.split(' ').map(stroke).collect::<Vec<_>>().join(" ")
}

#[test]
fn the_keys_of_a_mac_are_read_as_they_were_written() {
    let (mut window, folder) = with_a_file("mac-keys");
    let mut keys = app(&mut window).keybindings.borrow_mut();
    let mut seen = 0;
    for is_layer_on in [false, true] {
        keys.apply_layer(is_layer_on, true);
        for written in keys.entries().iter().map(|entry| entry.shortcut.as_str()).filter(|written| !written.is_empty()) {
            let shown = horizon_ui::display::shortcut_shown(written, true);
            assert_eq!(parse_chord(&as_written(&shown)), parse_chord(written), "{written} is {shown}");
            assert_eq!(parse_chord(&as_written(written)), parse_chord(written), "{written}");
            seen += 1;
        }
    }
    assert!(seen > 150, "{seen}");
    drop(keys);
    drop(window);
    let _ = fs::remove_dir_all(&folder);
}

/// The entries with a shortcut in a menu and the ones below it.
fn entries_of(menu: &MenuModel, out: &mut Vec<(String, String, u64)>) {
    for item in &menu.items {
        if let Some(below) = &item.submenu {
            entries_of(below, out);
        } else if let Some(id) = item.id.filter(|_| !item.shortcut.is_empty()) {
            out.push((item.label.clone(), as_written(&item.shortcut), id));
        }
    }
}

fn press_everything(window: &mut Window) -> Vec<String> {
    let app = app(window);
    app.shell_state.heard = Some(Vec::new());
    let mut all = Vec::new();
    for entry in app.keybindings.borrow().entries() {
        let taken = TAKEN_ELSEWHERE
            .iter()
            .any(|(id, _)| *id == entry.command_id);
        if !entry.shortcut.is_empty() && !taken {
            let action = resolve_command_action(&entry.command_id, &app.commands);
            let action = action.expect("a command of the table");
            all.push((entry.command_id.clone(), entry.shortcut.clone(), action));
        }
    }
    let mut menus = Vec::new();
    let id = app.shell_state.menus.widget_id().expect("a menu bar");
    let bar = app.ui.get::<MenuBar>(id).expect("mounted");
    let models = bar.menus().to_vec();
    for menu in &models {
        entries_of(menu, &mut menus);
    }
    for (label, shortcut, id) in menus {
        let widget = app.shell_state.menus.widget_id().expect("a menu bar");
        let action = Action::Command(id);
        let Some(action) = app.shell_state.menus.picked(widget, &action) else {
            continue;
        };
        let known = app
            .commands
            .iter()
            .any(|c| c.action == action && TAKEN_ELSEWHERE.iter().any(|(id, _)| *id == c.id));
        if !known {
            all.push((format!("the menu entry {label}"), shortcut, action));
        }
    }
    assert!(all.len() > 150, "{}", all.len());
    let mut wrong = Vec::new();
    for (name, shortcut, action) in all {
        if let Err(what) = try_keys(window, &shortcut, &action) {
            wrong.push(format!("{shortcut} of {name}: {what}"));
        }
    }
    wrong
}

#[test]
fn every_shortcut_starts_its_command() {
    let (mut window, folder) = with_a_file("all");
    let wrong = press_everything(&mut window);
    let _ = fs::remove_dir_all(&folder);
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn every_shortcut_like_in_visual_studio_starts_its_command() {
    let (mut window, folder) = with_a_file("vs");
    app(&mut window)
        .keybindings
        .borrow_mut()
        .apply_layer(true, true);
    app(&mut window).preferences_on_keybindings_changed();
    window.frame();
    let mut wrong = press_everything(&mut window);
    for &(id, written) in VISUAL_STUDIO_LAYER.iter().chain(VISUAL_STUDIO_EXTRAS) {
        let action = resolve_command_action(id, &app(&mut window).commands);
        match action {
            None => wrong.push(format!("{id} is no command")),
            Some(action) if !written.is_empty() => {
                if let Err(what) = try_keys(&mut window, written, &action) {
                    wrong.push(format!("{written} of {id}: {what}"));
                }
            }
            Some(_) => {}
        }
    }
    let _ = fs::remove_dir_all(&folder);
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Several commands have a key in places of their own, and then the one of the place is meant.
#[test]
fn the_keys_that_hex_comes_with_are_never_unclear() {
    let (mut window, folder) = with_a_file("unclear");
    for is_layer_on in [false, true] {
        let hex = app(&mut window);
        hex.keybindings.borrow_mut().apply_layer(is_layer_on, true);
        let keys = hex.keybindings.borrow();
        let mut unclear: Vec<_> = keys.conflicts().into_iter().map(|id| (keys.shortcut_of(id).unwrap_or_default(), id)).collect();
        unclear.sort_unstable();
        assert!(unclear.is_empty(), "with the keys of Visual Studio {is_layer_on}: {unclear:?}");
    }
    drop(window);
    let _ = fs::remove_dir_all(&folder);
}

/// Commands that start programs, ask the network or end the app.
pub(super) const LEAVE_ALONE: &[&str] = &[
    "agent",
    "ai.",
    "app.quit",
    "debug.continue",
    "debug.restart",
    "dusk.",
    "engine.",
    "extensions.",
    "file.reveal",
    "help.",
    "hidl.build",
    "lsp.set_up",
    "modules.",
    "preferences.import",
    "run.",
    "sample.",
    "tasks.",
    "terminal",
    "test.",
    "tools.start",
];

/// Commands that only do something with a program that is debugged, a notebook, a picture or a merge.
const NEED_MORE: &[&str] = &[
    "debug.",
    "designer.",
    "hidl.",
    "notebook.",
    "preview.",
    "vcs.merge",
    "table.",
];

#[test]
fn every_command_is_known_to_somebody() {
    let dialogs = Arc::new(InjectableDialogs::default());
    let _scope = PlatformDialogs::use_on_this_thread(dialogs);
    let (mut window, folder) = with_a_file("run");
    let catalogue = app(&mut window).commands.clone();
    let mut nobody = Vec::new();
    for command in catalogue {
        let skipped = LEAVE_ALONE
            .iter()
            .chain(NEED_MORE)
            .any(|start| command.id.starts_with(start));
        if skipped || !matches!(command.action, AppAction::RunCommand(_)) {
            continue;
        }
        let app = app(&mut window);
        app.dispatch(command.action.clone());
        let said = app.status.message.clone();
        if said.starts_with("Unknown command") || said.contains("not available here") {
            nobody.push(command.id);
        }
        app.set_status("", false);
    }
    drop(window);
    let _ = fs::remove_dir_all(&folder);
    assert!(nobody.is_empty(), "{nobody:?}");
}

#[test]
fn keys_in_the_find_box_leave_the_text_alone() {
    let (mut window, folder) = with_a_file("find");
    begin_again(&mut window);
    app(&mut window).dispatch(AppAction::FindInFile);
    window.frame();
    app(&mut window).shell_state.heard = Some(Vec::new());
    let entries = app(&mut window).keybindings.borrow().entries().to_vec();
    let edits = entries.iter().filter(|entry| {
        let id = entry.command_id.as_str();
        (id.starts_with("edit.") && !id.contains("find") && !id.contains("replace"))
            || id.starts_with("dawn.carets")
    });
    let mut wrong = Vec::new();
    for entry in edits {
        let Some(chord) = parse_chord(&entry.shortcut) else {
            continue;
        };
        if chord.first.key == Key::Escape {
            continue;
        }
        press(&mut window, chord.first);
        if let Some(second) = chord.second {
            press(&mut window, second);
        }
        let app = app(&mut window);
        let heard = std::mem::take(app.shell_state.heard.as_mut().expect("listening"));
        if !heard.is_empty() {
            wrong.push(format!("{} starts {heard:?}", entry.shortcut));
        }
        let text = app.with_mounted_editor(|code| code.document().text());
        assert_eq!(text.as_deref(), Some(TEXT), "{}", entry.shortcut);
    }
    let open = |window: &mut Window| {
        app(window).with_mounted_editor(|code| (code.is_find_open(), code.is_find_focused()))
    };
    assert_eq!(open(&mut window), Some((true, true)));
    press(
        &mut window,
        KeyStroke::new(Key::Escape, false, false, false),
    );
    let closed = open(&mut window);
    let _ = fs::remove_dir_all(&folder);
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    assert_eq!(closed, Some((false, false)));
}

/// In the text the same key is Quick Fix.
#[test]
fn alt_enter_in_the_find_box_selects_every_match() {
    let (mut window, folder) = with_a_file("select matches");
    begin_again(&mut window);
    app(&mut window).dispatch(AppAction::FindInFile);
    window.frame();
    let matches = app(&mut window).with_mounted_editor(|code| {
        code.set_find_query("e", "", horizon_text::FindOptions::default(), false);
        code.document().text().matches('e').count()
    });
    app(&mut window).shell_state.heard = Some(Vec::new());
    press(&mut window, KeyStroke::new(Key::Enter, false, false, true));
    let heard = app(&mut window).shell_state.heard.take().expect("listening");
    let seen = app(&mut window).with_mounted_editor(|code| (code.document().extra_carets().len() + 1, code.is_find_focused()));
    drop(window);
    let _ = fs::remove_dir_all(&folder);
    assert!(heard.is_empty(), "{heard:?}");
    assert!(matches > Some(1));
    assert_eq!(seen, matches.map(|matches| (matches, false)));
}

#[test]
fn escape_closes_the_suggestions_before_it_gives_up_the_carets() {
    let (mut window, folder) = with_a_file("escape");
    begin_again(&mut window);
    let shown = app(&mut window).with_mounted_editor(|code| {
        code.document_mut().add_caret_vertically(1);
        let request = code.begin_completion_request();
        let item = CompletionItem {
            label: "two".to_owned(),
            ..CompletionItem::default()
        };
        code.complete_request(request, vec![item])
    });
    assert_eq!(shown, Some(true));
    window.frame();
    let state = |window: &mut Window| {
        app(window).with_mounted_editor(|code| {
            let list = !code.services().completions().is_empty();
            (list, code.document().has_extra_carets())
        })
    };
    let mut seen = vec![state(&mut window)];
    for _ in 0..2 {
        press(
            &mut window,
            KeyStroke::new(Key::Escape, false, false, false),
        );
        seen.push(state(&mut window));
    }
    let _ = fs::remove_dir_all(&folder);
    assert_eq!(
        seen,
        [
            Some((true, true)),
            Some((false, true)),
            Some((false, false))
        ]
    );
}

#[test]
fn a_held_key_goes_on_until_it_is_let_go() {
    let (mut window, folder) = with_a_file("held");
    begin_again(&mut window);
    let alt = InputEvent::Modifiers(Modifiers {
        alt: true,
        ..Modifiers::default()
    });
    let key = |down, repeat| InputEvent::Key {
        key: Key::Up,
        down,
        repeat,
    };
    let line = |window: &mut Window| {
        window.frame();
        app(window).with_mounted_editor(|code| code.document().caret().line)
    };
    window.0.push_input(alt.clone());
    window.0.push_input(key(true, false));
    assert_eq!(line(&mut window), Some(1));
    window.0.push_input(key(true, true));
    assert_eq!(line(&mut window), Some(0));
    let text = "    two(2);\nfn main() {\n    one(1);\n    three(3);\n}\n";
    let now = app(&mut window).with_mounted_editor(|code| code.document().text());
    assert_eq!(now.as_deref(), Some(text));
    // Let go, a repeat belongs to nobody here any more.
    window.0.push_input(key(false, false));
    window.frame();
    app(&mut window).shell_state.heard = Some(Vec::new());
    window.0.push_input(key(true, true));
    window.frame();
    let heard = app(&mut window).shell_state.heard.take();
    let _ = fs::remove_dir_all(&folder);
    assert_eq!(heard, Some(Vec::new()));
}

#[test]
fn the_unsaved_mark_comes_with_the_first_letter_and_goes_with_undo() {
    let (mut window, folder) = with_a_file("mark");
    begin_again(&mut window);
    let marked = |window: &mut Window| {
        window.frame();
        let app = app(window);
        assert!(!app.tabs_dirty, "the strip is made in the same frame");
        !app.documents_state.shown_unsaved.is_empty()
    };
    assert!(!marked(&mut window));
    window.0.push_input(InputEvent::Text("x".to_owned()));
    assert!(marked(&mut window));
    app(&mut window).with_mounted_editor(|code| code.document_mut().undo());
    assert!(!marked(&mut window));
    let _ = fs::remove_dir_all(&folder);
}

/// Words and ends of lines and texts are reached with other keys on a Mac than elsewhere, in the code
/// and in a box alike.
#[test]
fn caret_keys_go_as_far_as_on_other_programs_of_this_system() {
    let (mut window, folder) = with_a_file("caret-keys");
    begin_again(&mut window);
    let mac = cfg!(target_os = "macos");
    let stroke = |key, control, shift, alt| KeyStroke::new(key, control, shift, alt);
    // (key, held, selected or what is left) from "one two| three" in the middle of three lines.
    let word = |key, shift| stroke(key, !mac, shift, mac);
    let line = |key, shift| match (mac, key) {
        (true, key) => stroke(key, true, shift, false),
        (false, Key::Left) => stroke(Key::Home, false, shift, false),
        (false, _) => stroke(Key::End, false, shift, false),
    };
    let text = |key, shift| match (mac, key) {
        (true, key) => stroke(key, true, shift, false),
        (false, Key::Up) => stroke(Key::Home, true, shift, false),
        (false, _) => stroke(Key::End, true, shift, false),
    };
    let selects = [
        (word(Key::Left, true), "two"),
        (word(Key::Right, true), if mac { " three" } else { " " }),
        (line(Key::Left, true), "one two"),
        (line(Key::Right, true), " three"),
        (text(Key::Up, true), "first\none two"),
        (text(Key::Down, true), " three\nlast"),
    ];
    let reset = |window: &mut Window| {
        app(window).with_mounted_editor(|code| {
            code.document_mut()
                .set_text("first\none two three\nlast".to_owned());
            code.document_mut().move_to(TextPosition::new(1, 7), false);
        });
    };
    for (stroke, wanted) in selects {
        reset(&mut window);
        press(&mut window, stroke);
        let got = app(&mut window).with_mounted_editor(|code| code.document().selected_text());
        // Whether the blank belongs to the word is the same on every system and not the matter here.
        let got = got.expect("the code");
        assert!(
            got == wanted || got.trim() == wanted.trim() && !wanted.contains('\n'),
            "{stroke} selects {got:?} and not {wanted:?}"
        );
    }
    let mut deletes = vec![(word(Key::Backspace, false), "one  three")];
    if mac {
        deletes.push((stroke(Key::Backspace, true, false, false), " three"));
        deletes.push((stroke(Key::Delete, true, false, false), "one two"));
    }
    for &(stroke, wanted) in &deletes {
        reset(&mut window);
        press(&mut window, stroke);
        let got = app(&mut window).with_mounted_editor(|code| code.document().text());
        assert_eq!(
            got.as_deref(),
            Some(format!("first\n{wanted}\nlast").as_str()),
            "{stroke}"
        );
    }

    // The list for everything has a line of its own.
    app(&mut window).dispatch(AppAction::OpenQuickOpen);
    window.frame();
    window.frame();
    window.types("one two");
    press(&mut window, word(Key::Backspace, false));
    let query = |window: &mut Window| app(window).nav_picker_query().expect("a list").trim_end().to_owned();
    assert_eq!(query(&mut window), "one");
    if mac {
        press(&mut window, stroke(Key::Backspace, true, false, false));
        assert_eq!(query(&mut window), "");
    }
    let _ = fs::remove_dir_all(&folder);
}

/// What a language server answers for the place the caret is at.
fn answer(window: &mut Window, text: &str) {
    let app = app(window);
    let mark = app.tools_request_origin(None).expect("a caret");
    let item = horizon_tooling::Completion {
        text: text.to_owned(),
        detail: String::new(),
        insert_text: None,
        parameters: String::new(),
        origin: String::new(),
        filter: None,
        snippet: None,
        commit: String::new(),
        preselect: false,
        documentation: String::new(),
        kind: "value",
        additional_edits: Vec::new(),
        replacement_start: None,
        replacement_end: None,
        resolve_item: None,
    };
    app.tools_state.intelligence.completion = Some(CompletionSession {
        mark,
        items: vec![item],
        incomplete: false,
    });
}

#[test]
fn suggestions_come_back_after_a_space_and_stay_away_after_escape() {
    let (mut window, folder) = with_a_file("suggestions");
    begin_again(&mut window);
    let shown = |window: &mut Window| {
        window.frame();
        app(window).with_mounted_editor(|code| !code.services().completions().is_empty())
    };
    let mut seen = Vec::new();
    // `name:` has a list, the space behind it closes it, and the server has the same again for there.
    window.types(":");
    answer(&mut window, "Point");
    seen.push(shown(&mut window));
    window.types(" ");
    seen.push(shown(&mut window));
    answer(&mut window, "Point");
    seen.push(shown(&mut window));
    // The answer can be there before the closed list was noticed.
    let closed = app(&mut window)
        .with_mounted_editor(|code| code.services_mut().close_completions())
        .is_some();
    app(&mut window).with_mounted_editor(|code| code.insert_text("x: "));
    answer(&mut window, "Point");
    seen.push(Some(closed));
    seen.push(shown(&mut window));
    // Put away by hand, a late answer for the same place doesn't open it again.
    let escape = KeyStroke::new(Key::Escape, false, false, false);
    press(&mut window, escape);
    seen.push(shown(&mut window));
    answer(&mut window, "Point");
    seen.push(shown(&mut window));
    window.types("P");
    answer(&mut window, "Point");
    seen.push(shown(&mut window));
    let _ = fs::remove_dir_all(&folder);
    assert_eq!(
        seen,
        [true, false, true, true, true, false, false, true].map(Some),
        "after a colon, a space, its answer, a close, a quick answer, Escape, a late answer, a letter"
    );
}

#[test]
fn the_shell_keeps_its_keys_and_the_rest_works_from_the_terminal() {
    let stroke = |keys: &str| parse_chord(keys).expect("keys").first;
    for (keys, elsewhere, mac) in [
        ("Ctrl+P", false, false),
        ("Ctrl+,", false, false),
        ("Ctrl+1", false, false),
        ("Ctrl+Shift+M", false, false),
        // End of input, forward, the last word, the last command, a whole line.
        ("Ctrl+D", true, false),
        ("Ctrl+F", true, false),
        ("Ctrl+W", true, false),
        ("Ctrl+K", true, false),
        ("Ctrl+Left", true, false),
        ("Ctrl+Shift+Left", true, false),
        ("Ctrl+Alt+P", true, false),
        ("Alt+B", true, true),
        ("F5", true, true),
        ("Tab", true, true),
    ] {
        let keys_of = |mac| super::shell::belongs_to_the_shell(stroke(keys), mac);
        assert_eq!(keys_of(false), elsewhere, "{keys}");
        assert_eq!(keys_of(true), mac, "{keys} on macOS");
    }
}

/// Whoever has seen something in a menu looks for it in the palette by its name.
#[test]
fn the_palette_has_what_the_menus_offer() {
    let (mut window, folder) = with_a_file("palette-of-menus");
    if app(&mut window).extensions.get("snippets").is_none() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/extensions");
        app(&mut window).discover_extensions(Some(&root), None);
    }
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(45);
    while app(&mut window).extensions_still_start() {
        assert!(std::time::Instant::now() < deadline, "waiting for bundled extensions to start");
        window.frame();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let app = app(&mut window);
    let (rows, _) = app.shell_all_commands();
    assert!(rows.iter().any(|row| row.id == "snippets.insert"));
    assert!(app.extensions.commands().iter().any(|command| command.extension_id == "snippets" && command.title.starts_with("Insert")));
    let state = app.shell_menu_state();
    let offered = crate::menus::palette_commands(&state, &app.shell_menu_keys());
    assert!(offered.len() > 150, "{}", offered.len());
    for entry in &offered {
        let is_it = |row: &crate::palette::PaletteCommand| {
            let known = app.commands.iter().find(|known| known.id == row.id);
            row.action == entry.action || known.is_some_and(|known| is_same_command(known, &entry.action))
        };
        assert!(rows.iter().any(is_it), "{} > {} isn't in the palette", entry.category, entry.label);
    }
    for id in crate::menus::tests::ONLY_IN_THE_PALETTE {
        assert!(rows.iter().any(|row| row.id == *id), "{id} has left the menus and isn't in the palette");
    }
    let keyboard = rows.iter().find(|row| row.label.starts_with("Keyboard Shortcuts")).expect("the shortcuts");
    assert!(keyboard.enabled && keyboard.shortcut == crate::settings::keys_shown("Ctrl+K Ctrl+S"), "{keyboard:?}");
    // None of them stands there twice.
    let mut names: Vec<_> = rows.iter().map(|row| (row.category.as_str(), row.label.trim_end_matches('.'))).collect();
    names.sort_unstable();
    let twice: Vec<_> = names.windows(2).filter(|pair| pair[0] == pair[1]).map(|pair| pair[0]).collect();
    assert!(twice.is_empty(), "{twice:?}");
    drop(window);
    let _ = fs::remove_dir_all(folder);
}

#[test]
fn a_selection_is_copied_with_its_colours_and_without() {
    let (mut window, folder) = with_a_file("copied-colours");
    let ctrl = |key: Key| KeyStroke { key, control: true, shift: false, alt: false, raw_control: false };
    press(&mut window, ctrl(Key::A));
    window.types("let a = 1 < 2;");
    press(&mut window, ctrl(Key::A));
    let app = app(&mut window);
    assert!(app.documents_run_command("edit.copy_with_colors"));
    let (html, text) = app.shell_take_copied_html().expect("something copied");
    assert_eq!(text, "let a = 1 < 2;");
    assert!(html.contains("&lt;") && html.contains("color: #"), "{html}");
    assert!(app.shell_take_copied_html().is_none());
    drop(window);
    let _ = fs::remove_dir_all(folder);
}

/// Both counted bytes, so behind a word with an umlaut they were a letter too far.
#[test]
fn a_column_counts_letters_in_the_status_bar_and_in_go_to_line() {
    let (mut window, folder) = with_a_file("columns");
    let ctrl = |key: Key| KeyStroke { key, control: true, shift: false, alt: false, raw_control: false };
    press(&mut window, ctrl(Key::Home));
    window.types("größe ");
    window.frame();
    assert_eq!(app(&mut window).shown_status[3], "Line 1, column 7");

    press(&mut window, ctrl(Key::G));
    window.types("1:5");
    window.frame();
    window.key(Key::Enter, None);
    window.frame();
    assert_eq!(app(&mut window).shown_status[3], "Line 1, column 5");
    window.types("!");
    assert!(window.text().starts_with("größ!e "), "{}", window.text());
    drop(window);
    let _ = fs::remove_dir_all(folder);
}

/// Who knew a command by the name it had before still finds it, and sees what it is called now.
#[test]
fn a_command_is_found_by_its_earlier_name() {
    let (mut window, folder) = with_a_file("earlier-names");
    let app = app(&mut window);
    // The commands of the excerpts are only in the list while there are some.
    app.multibuffer_open_search("main", &[(folder.join("project/main.rs"), 0)]);
    let (commands, _) = app.shell_all_commands();
    let found = |query: &str| find_commands(&commands, &Default::default(), &[], query, &[]);
    for (id, name) in crate::palette::OLD_NAMES {
        let command = commands.iter().find(|command| command.id == *id).unwrap_or_else(|| panic!("{id} isn't in the palette"));
        assert_ne!(command.label.trim_end_matches('.'), *name, "{id} is still called so");
        assert!(found(name).iter().take(5).any(|found| commands[found.at].id == *id), "{name} doesn't find {id}");
    }
    // What is called so now comes first.
    let first = &commands[found("Toggle Maximized Pane")[0].at];
    assert_eq!(first.id, "terminal.toggle_zoom");
    drop(window);
    let _ = fs::remove_dir_all(folder);
}

/// Words that aren't in the label find a command too. "Dock" is what the button of the Engine window says.
#[test]
fn the_engine_window_is_found_by_what_people_call_it() {
    let (mut window, folder) = with_a_file("other-words");
    let app = app(&mut window);
    let (commands, _) = app.shell_all_commands();
    for query in ["dock", "undock", "pop out", "detach", "window", "own window", "display", "monitor", "second window"] {
        let found = find_commands(&commands, &Default::default(), &[], query, &[]);
        let names: Vec<&str> = found.iter().take(8).map(|found| commands[found.at].label.as_str()).collect();
        assert!(found.iter().take(8).any(|found| commands[found.at].id == "engine.pop_out"), "{query} finds {names:?}");
    }
    drop(window);
    let _ = fs::remove_dir_all(folder);
}

#[test]
fn the_palette_runs_the_commands_of_the_terminal() {
    let (mut window, folder) = with_a_file("terminal-commands");
    let run = |window: &mut Window, id: &str| {
        app(window).queue.push(AppAction::RunCommand(id.to_owned()));
        window.frame();
        window.frame();
    };
    run(&mut window, "terminal.clear");
    assert_eq!(app(&mut window).status.message, "No terminal open");
    assert!(!app(&mut window).bottom_visible, "and none is opened for it");

    run(&mut window, "terminal.find");
    assert_eq!(app(&mut window).terminal_with(|terminal| terminal.is_finding()), Some(true));
    let panes = |window: &mut Window| {
        app(window).terminal_with(|terminal| terminal.active_tab().map_or(0, |tab| tab.splits.panes().len()))
    };
    assert_eq!(panes(&mut window), Some(1));
    run(&mut window, "terminal.split_down");
    assert_eq!(panes(&mut window), Some(2));
    run(&mut window, "terminal.close_pane");
    // It slides shut first.
    let end = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while panes(&mut window) != Some(1) {
        assert!(std::time::Instant::now() < end, "it stays open");
        window.frame();
    }
    run(&mut window, "terminal.next_tab");
    assert_eq!(app(&mut window).status.message, "No other terminal");
    run(&mut window, "terminal.close_tab");
    assert_eq!(app(&mut window).terminal_with(|terminal| terminal.tab_count()), Some(0));
    drop(window);
    let _ = fs::remove_dir_all(folder);
}

#[test]
fn the_selected_text_is_run_in_the_terminal_and_the_keyboard_stays_in_the_code() {
    let (mut window, folder) = with_a_file("terminal-selection");
    let run = |window: &mut Window, text: &str| {
        app(window).with_mounted_editor(|code| {
            code.document_mut().set_text(text.to_owned());
            code.document_mut().move_to(TextPosition::new(0, 0), false);
        });
        app(window).queue.push(AppAction::RunCommand("terminal.run_selection".to_owned()));
        window.frame();
        window.frame();
    };
    run(&mut window, "\necho no\n");
    assert_eq!(app(&mut window).status.message, "Nothing to run");
    assert!(!app(&mut window).bottom_visible, "and no terminal is opened for it");

    run(&mut window, "echo of-the-code\necho no\n");
    assert!(app(&mut window).bottom_visible);
    assert_eq!(app(&mut window).terminal_with(|terminal| terminal.tab_count()), Some(1));
    assert!(app(&mut window).shell_command_context().editor_focused);
    drop(window);
    let _ = fs::remove_dir_all(folder);
}

/// The panel at the bottom is only built when it is first shown, long after the folder was opened.
#[test]
fn the_first_terminal_starts_in_the_folder_that_is_open() {
    let (mut window, folder) = with_a_file("terminal-folder");
    let app = app(&mut window);
    assert!(app.terminal_panel.is_none(), "it was built before, and this test says nothing");
    app.terminal_reveal();
    let start = app.terminal_with(|terminal| terminal.resolve_cwd(None, None)).unwrap();
    assert_eq!(start.map(std::path::PathBuf::from), Some(folder.join("project")));
    drop(window);
    let _ = fs::remove_dir_all(folder);
}

#[test]
fn quick_open_works_from_the_terminal_and_gives_it_back() {
    let (mut window, folder) = with_a_file("terminal-keys");
    let to_the_terminal = |window: &mut Window| {
        let app = app(window);
        app.terminal_reveal();
        app.terminal_with(|terminal| {
            if terminal.active_pane().is_none() {
                terminal.open_tab(None, None, false);
            }
        });
        app.terminal_reveal();
        window.frame();
        assert!(app_context(window).terminal_focused);
    };
    let stroke = |keys: &str| parse_chord(keys).expect("keys").first;
    to_the_terminal(&mut window);
    press(&mut window, stroke("Ctrl+P"));
    assert!(app(&mut window).nav_picker_open());
    press(&mut window, stroke("Escape"));
    assert!(
        app_context(&mut window).terminal_focused,
        "it has the keys again"
    );

    // Its search has the key of every search, the one in all files comes from there too.
    press(&mut window, stroke("Ctrl+F"));
    let searches = |window: &mut Window| {
        let search = app(window).terminal_with(|terminal| terminal.is_finding());
        search == Some(true)
    };
    assert!(searches(&mut window));
    press(&mut window, stroke("Escape"));
    assert!(!searches(&mut window));
    to_the_terminal(&mut window);
    press(&mut window, stroke("Ctrl+Shift+F"));
    assert!(!searches(&mut window) && !app_context(&mut window).terminal_focused);
    assert_eq!(app(&mut window).sidebar_view, crate::SidebarView::Search);
    to_the_terminal(&mut window);
    press(&mut window, stroke("Ctrl+Shift+P"));
    assert!(app(&mut window).nav_picker_open());
    press(&mut window, stroke("Escape"));
    to_the_terminal(&mut window);

    // A full screen program gets the keys with Control. On macOS the terminal's are with Command.
    let search_key = Modifiers {
        control: !cfg!(target_os = "macos"),
        super_key: cfg!(target_os = "macos"),
        ..Modifiers::default()
    };
    let takes_it = |window: &mut Window| {
        let key = app(window).terminal_with(|terminal| terminal.match_shortcut(Key::F, search_key));
        key.flatten().is_some()
    };
    assert!(takes_it(&mut window));
    let writes = |window: &mut Window, what: &str| {
        app(window)
            .terminal_with(|terminal| terminal.active_pane_mut().expect("a pane").feed_str(what));
    };
    writes(&mut window, "\x1b[?1049h");
    assert_eq!(takes_it(&mut window), cfg!(target_os = "macos"));
    writes(&mut window, "\x1b[?1049l");
    assert!(takes_it(&mut window));

    // No key closes the file in front.
    press(&mut window, stroke("Ctrl+W"));
    assert_eq!(app(&mut window).editor.tab_summaries().len(), 1);
    let _ = fs::remove_dir_all(&folder);
}

fn app_context(window: &mut Window) -> CommandContext {
    app(window).shell_command_context()
}
