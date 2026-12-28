//! No key and no command changes a text or a file by accident, and one undo takes back what is meant to.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use horizon::ui::platform::{InjectableDialogs, PlatformDialogs};
use horizon_input::{InputEvent, Key};
use horizon_text::TextPosition;
use horizon_ui::commands::KeyStroke;

use crate::app::commands::{CommandContext, resolve_command_action};
use crate::app::shortcut_tests::{LEAVE_ALONE, TEXT, app, begin_again, list_answers, press, with_a_file};
use crate::app::tools::sessions::RenameSession;
use crate::app::typing_tests::Window;
use crate::bridge::{AppAction, SidebarView};
use crate::test_parts::{Part, in_parts};
use crate::workspace::ExplorerPanel;

/// Every file of a folder and what is in it.
fn files(folder: &Path, out: &mut BTreeMap<PathBuf, Vec<u8>>) {
    for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() {
            files(&path, out);
        } else {
            out.insert(path.clone(), fs::read(&path).unwrap_or_default());
        }
    }
}

fn on_disk(folder: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut out = BTreeMap::new();
    files(&folder.join("project"), &mut out);
    out
}

pub(super) fn text(window: &mut Window) -> Option<String> {
    app(window).with_mounted_editor(|code| code.document().text())
}

/// Every key a keyboard has, with every way to hold Control, Shift and Alt, and on a Mac Command too. Each part of a
/// test has its share.
fn strokes(part: Part) -> impl Iterator<Item = KeyStroke> {
    every_stroke().enumerate().filter(move |(n, _)| part.has(*n)).map(|(_, stroke)| stroke)
}

fn every_stroke() -> impl Iterator<Item = KeyStroke> {
    let keys = Key::ALL.iter().copied().filter(|key| {
        let odd = key.name().starts_with("World")
            || key.name().starts_with("Keypad") && *key != Key::KeypadEnter
            || (Key::F13.value()..=Key::F25.value()).contains(&key.value());
        !odd && !key.is_modifier()
    });
    let ways = if cfg!(target_os = "macos") { 16 } else { 8 };
    keys.flat_map(move |key| {
        (0..ways).map(move |held| KeyStroke {
            raw_control: held & 8 != 0,
            ..KeyStroke::new(key, held & 1 != 0, held & 2 != 0, held & 4 != 0)
        })
    })
    // These say the same with either.
    .filter(|stroke| {
        !stroke.raw_control || !matches!(stroke.key, Key::Space | Key::Tab | Key::GraveAccent)
    })
}

/// The commands whose work it is to change the text.
const CHANGE_THE_TEXT: &[&str] = &[
    "edit.comment_selection",
    "edit.copy_line_down",
    "edit.copy_line_up",
    "edit.cut",
    "edit.delete_line",
    "edit.delete_word_backward",
    "edit.delete_word_forward",
    "edit.delete_previous_subword",
    "edit.delete_next_subword",
    "edit.duplicate_line",
    "edit.indent",
    "edit.join_lines",
    "edit.move_line_down",
    "edit.move_line_up",
    "edit.open_line_above",
    "edit.open_line_below",
    "edit.outdent",
    "edit.paste",
    "edit.toggle_block_comment",
    "edit.toggle_comment",
    "edit.remove_brackets",
    "edit.transpose",
    "edit.sort_lines",
    "edit.sort_lines_backward",
    "edit.remove_double_lines",
    "edit.reverse_lines",
    "edit.trim_line_ends",
    "edit.replace_unusual",
    "edit.indent_with_spaces",
    "edit.indent_with_tabs",
    "edit.upper_case",
    "edit.lower_case",
    "edit.title_case",
    "edit.snake_case",
    "edit.camel_case",
    "edit.pascal_case",
    "edit.kebab_case",
];

/// Those of them that find nothing to do in [`TEXT`], and what they get instead.
const NEED_MESS: &[&str] = &[
    "edit.remove_double_lines",
    "edit.trim_line_ends",
    "edit.replace_unusual",
    "edit.indent_with_spaces",
    "edit.lower_case",
    "edit.snake_case",
    "edit.camel_case",
    "edit.kebab_case",
];
const MESS: &str = "fn Main_One() {\n\tone(1);  \n\tone(1);  \n}\u{200b}\n";

/// These open the settings of the project as text, and make the file they open where there is none.
const MAKE_A_FILE: &[&str] = &["settings.open_project_file"];

/// The keys the text itself changes something for.
fn writes(stroke: KeyStroke) -> bool {
    let KeyStroke {
        key,
        control,
        shift,
        alt,
        raw_control: _,
    } = stroke;
    match key {
        Key::Enter | Key::KeypadEnter | Key::Tab | Key::Backspace | Key::Delete => true,
        Key::Slash => control,
        Key::A => shift && alt,
        Key::X => control && !shift && !alt,
        // Undo is what the test presses itself, and these take that back.
        Key::Y => control,
        Key::Z => control && shift,
        _ => false,
    }
}

pub(super) const ESCAPE: KeyStroke = KeyStroke::new(Key::Escape, false, false, false);
const UNDO: KeyStroke = KeyStroke::new(Key::Z, true, false, false);

in_parts!(a_key_in_the_code_changes_it_only_when_it_is_meant_to, keys_in_the_code, one two three four);

fn keys_in_the_code(part: Part) {
    let (mut window, mut folder) = with_a_file("safe-code");
    let mut before = on_disk(&folder);
    app(&mut window).shell_state.heard = Some(Vec::new());
    let (mut wrong, mut changed) = (Vec::new(), 0);
    for stroke in strokes(part) {
        if app(&mut window).dusk_active() {
            // The code is not on the screen any more.
            let _ = fs::remove_dir_all(&folder);
            (window, folder) = with_a_file("safe-code");
            before = on_disk(&folder);
            app(&mut window).shell_state.heard = Some(Vec::new());
        }
        begin_again(&mut window);
        press(&mut window, stroke);
        if text(&mut window).as_deref() != Some(TEXT) {
            changed += 1;
            if !writes(stroke) {
                wrong.push(format!("{stroke:?} changes the text"));
            }
            press(&mut window, UNDO);
            if text(&mut window).as_deref() != Some(TEXT) {
                wrong.push(format!("one undo does not take back {stroke:?}"));
            }
        }
        if on_disk(&folder) != before {
            wrong.push(format!("{stroke:?} changes the files"));
            before = on_disk(&folder);
        }
    }
    let _ = fs::remove_dir_all(&folder);
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    assert!(changed > 15 / part.of, "the keys arrive, {changed}");
}

in_parts!(a_command_changes_the_text_only_when_it_is_meant_to, commands_on_the_text, one two three four five six);

fn commands_on_the_text(part: Part) {
    let dialogs = Arc::new(InjectableDialogs::default());
    let _scope = PlatformDialogs::use_on_this_thread(dialogs);
    let (mut window, mut folder) = with_a_file("safe-commands");
    let before: Vec<_> = on_disk(&folder).into_values().collect();
    let commands = app(&mut window).commands.clone();
    let known = |id: &&str| commands.iter().any(|command| command.id == *id);
    assert!(CHANGE_THE_TEXT.iter().all(known), "a command that isn't there any more");
    let commands: Vec<_> = commands.iter().enumerate().filter(|(n, _)| part.has(*n)).map(|(_, command)| command).collect();
    let mut meant: Vec<_> = CHANGE_THE_TEXT.iter().copied().filter(|id| commands.iter().any(|it| it.id == *id)).collect();
    let (mut wrong, mut changed) = (Vec::new(), Vec::new());
    for command in commands {
        let id = command.id;
        if LEAVE_ALONE.iter().any(|start| id.starts_with(start)) {
            continue;
        }
        begin_again(&mut window);
        let given = if NEED_MESS.contains(&id) { MESS } else { TEXT };
        let set = |window: &mut Window, text: &str| {
            app(window).with_mounted_editor(|code| {
                code.document_mut().set_text(text.to_owned());
                code.document_mut().move_to(TextPosition::new(0, 5), false);
            });
        };
        if given != TEXT {
            set(&mut window, given);
        }
        app(&mut window).dispatch(command.action.clone());
        // The clipboard of Windows holds what somebody copied last, or nothing. The text comes from here instead, and a
        // command that asks gets its answer, or it would take the one of the next.
        let asked = app(&mut window).shell_take_clipboard_requests();
        assert!(id != "edit.paste" || asked == 1, "{asked}");
        for _ in 0..asked {
            app(&mut window).shell_clipboard_text(if id == "edit.paste" { "pasted" } else { "" });
        }
        window.frame();
        window.frame();
        let main = |window: &mut Window| {
            let tab = app(window).editor.active_tab();
            tab.and_then(|tab| tab.path())
                .is_some_and(|path| path.ends_with("main.rs"))
        };
        if main(&mut window) && text(&mut window).as_deref() != Some(given) {
            changed.push(id);
            press(&mut window, UNDO);
            let after = text(&mut window);
            if after.as_deref() != Some(given) {
                wrong.push(format!("one undo does not take back {id}: {after:?}"));
            }
        }
        if given != TEXT {
            set(&mut window, TEXT);
        }
        let disk: Vec<_> = on_disk(&folder).into_values().collect();
        if disk != before && !MAKE_A_FILE.contains(&id) {
            wrong.push(format!("{id} changes the files"));
        }
        for _ in 0..2 {
            press(&mut window, ESCAPE);
        }
        let ctx = app(&mut window).shell_command_context();
        let as_before = ctx.editor_focused
            && !ctx.modal_open
            && main(&mut window)
            && app(&mut window).editor.tabs().len() == 1
            && text(&mut window).as_deref() == Some(TEXT);
        if !as_before || disk != before {
            let _ = fs::remove_dir_all(&folder);
            (window, folder) = with_a_file("safe-commands");
        }
    }
    let _ = fs::remove_dir_all(&folder);
    changed.sort_unstable();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    meant.sort_unstable();
    assert_eq!(changed, meant);
}

/// A place someone can write in that is not the code.
pub(super) struct Place {
    pub(super) name: &'static str,
    open: fn(&mut Window, &Path),
    /// Whether it has the keyboard.
    there: fn(&CommandContext) -> bool,
}

fn start(window: &mut Window, action: AppAction) {
    app(window).dispatch(action);
}

pub(super) const PLACES: &[Place] = &[
    Place {
        name: "find",
        open: |window, _| start(window, AppAction::FindInFile),
        there: |ctx| ctx.find_bar_focused,
    },
    Place {
        name: "replace",
        open: |window, _| {
            start(window, AppAction::ReplaceInFile);
            window.frame();
            press(window, KeyStroke::new(Key::Tab, false, false, false));
        },
        there: |ctx| ctx.find_bar_focused,
    },
    Place {
        name: "project search",
        open: |window, _| start(window, AppAction::OpenFindInFiles),
        there: |ctx| ctx.text_focused && !ctx.palette_open,
    },
    Place {
        name: "project replace",
        open: |window, _| start(window, AppAction::ReplaceInFiles),
        there: |ctx| ctx.text_focused && !ctx.palette_open,
    },
    Place {
        name: "quick open",
        open: |window, _| start(window, AppAction::OpenQuickOpen),
        there: |ctx| ctx.palette_open,
    },
    Place {
        name: "command palette",
        open: |window, _| start(window, AppAction::ToggleCommandPalette),
        there: |ctx| ctx.palette_open,
    },
    Place {
        name: "go to line",
        open: |window, _| start(window, AppAction::OpenGoToLine),
        there: |ctx| ctx.palette_open,
    },
    Place {
        name: "rename",
        open: |window, _| {
            let app = app(window);
            app.focus_editor_slot();
            let mark = app.tools_request_origin(None).expect("a caret");
            app.tools_state.intelligence.rename = Some(RenameSession {
                mark,
                placeholder: "two".to_owned(),
                range: None,
            });
        },
        there: |ctx| ctx.modal_open,
    },
    Place {
        name: "settings",
        open: |window, _| start(window, AppAction::OpenSettings),
        there: |ctx| ctx.modal_open || ctx.text_focused,
    },
    Place {
        name: "name in the tree",
        open: |window, folder| {
            let file = folder.join("project").join("main.rs");
            let app = app(window);
            if !app.sidebar_visible || app.sidebar_view != SidebarView::Explorer {
                app.dispatch(AppAction::ShowSidebarView(SidebarView::Explorer));
            }
            let id = app.explorer_panel;
            app.with_sidebar_ui(|ui| {
                let panel = id.and_then(|id| ui.get_mut::<ExplorerPanel>(id));
                panel.expect("the tree").begin_rename(&file);
            });
            app.sidebar_take_keyboard(id);
        },
        there: |ctx| ctx.text_focused && !ctx.palette_open,
    },
    Place {
        name: "terminal",
        open: |window, _| {
            let app = app(window);
            app.terminal_with(|terminal| {
                if terminal.tabs().is_empty() {
                    // Without a shell, the keys are for nobody then.
                    terminal.open_tab(None, None, false);
                }
            });
            app.terminal_reveal();
        },
        there: |ctx| ctx.terminal_focused && !ctx.palette_open,
    },
];

fn keyboard_is_there(window: &mut Window, place: &Place) -> bool {
    let ctx = app(window).shell_command_context();
    // An open menu takes the keys from everything.
    !ctx.popup_open && (place.there)(&ctx)
}

pub(super) fn go_to(window: &mut Window, folder: &Path, place: &Place) {
    begin_again(window);
    (place.open)(window, folder);
    window.frame();
    window.frame();
    let ctx = app(window).shell_command_context();
    assert!((place.there)(&ctx), "{}: {ctx:?}", place.name);
    // Enter runs the command that fits what is in the palette, and some of them open another file. None fits this.
    let typed = if place.name == "command palette" { "zqzq" } else { "two" };
    window.0.push_input(InputEvent::Text(typed.to_owned()));
    window.frame();
    list_answers(window);
}

/// Every key in one of the places. The commands they start are only listened to, what those do to the
/// text is looked at above.
fn keys_in(place: &Place, part: Part) -> Vec<String> {
    let dialogs = Arc::new(InjectableDialogs::default());
    let _scope = PlatformDialogs::use_on_this_thread(dialogs);
    let name = format!("safe-{}", place.name.replace(' ', "-"));
    let (mut window, mut folder) = with_a_file(&name);
    let mut before = on_disk(&folder);
    let mut wrong = Vec::new();
    for stroke in strokes(part) {
        if app(&mut window).dusk_active() {
            let _ = fs::remove_dir_all(&folder);
            (window, folder) = with_a_file(&name);
            before = on_disk(&folder);
        }
        app(&mut window).shell_state.heard = Some(Vec::new());
        // Ctrl+Backspace has emptied the palette before the Enter of the keypad comes, which then runs the first command. And Tab
        // has gone on to the field of Replace, where Enter replaces. That field is always there now, below that of Find.
        let runs = matches!(place.name, "command palette" | "find") && matches!(stroke.key, Key::Enter | Key::KeypadEnter);
        if runs || !keyboard_is_there(&mut window, place) {
            go_to(&mut window, &folder, place);
            app(&mut window).shell_state.heard = Some(Vec::new());
        }
        press(&mut window, stroke);
        list_answers(&mut window);
        let now = text(&mut window);
        if now.as_deref() != Some(TEXT) {
            wrong.push(format!("{}: {stroke:?} makes it {now:?}", place.name));
        }
        if on_disk(&folder) != before {
            if place.name == "name in the tree"
                && matches!(stroke.key, Key::Enter | Key::KeypadEnter)
            {
                // That is the new name.
                let _ = fs::remove_dir_all(&folder);
                (window, folder) = with_a_file(&name);
            } else {
                wrong.push(format!("{}: {stroke:?} changes the files", place.name));
            }
            before = on_disk(&folder);
        }
        let app = app(&mut window);
        let heard = app.shell_state.heard.take().unwrap_or_default();
        for action in heard {
            let edits = CHANGE_THE_TEXT
                .iter()
                .any(|id| resolve_command_action(id, &app.commands).as_ref() == Some(&action));
            if edits {
                wrong.push(format!("{}: {stroke:?} starts {action:?}", place.name));
            }
        }
    }
    drop(window);
    let _ = fs::remove_dir_all(&folder);
    wrong
}

fn leaves_the_code_alone(names: &[&str], part: Part) {
    let places = PLACES.iter().filter(|place| names.contains(&place.name));
    let wrong: Vec<_> = places.map(|place| keys_in(place, part)).collect();
    assert_eq!(wrong.len(), names.len(), "a place that is not known");
    let wrong = wrong.concat();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

in_parts!(
    a_key_in_the_find_bar_leaves_the_code_alone,
    |part| leaves_the_code_alone(&["find", "replace"], part),
    one two three four five six
);
in_parts!(
    a_key_in_a_panel_leaves_the_code_alone,
    |part| leaves_the_code_alone(&["project search", "project replace", "name in the tree"], part),
    one two three four five six seven eight
);
in_parts!(
    a_key_in_a_picker_leaves_the_code_alone,
    |part| leaves_the_code_alone(&["quick open", "command palette", "go to line"], part),
    one two three four five six seven eight
);
in_parts!(
    a_key_in_a_dialog_leaves_the_code_alone,
    |part| leaves_the_code_alone(&["rename", "settings"], part),
    one two three four five six
);
in_parts!(
    a_key_in_the_terminal_leaves_the_code_alone,
    |part| leaves_the_code_alone(&["terminal"], part),
    one two three
);
