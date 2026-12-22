//! Every shortcut that stands in a menu, in the palette or in the settings starts its command.

use std::fs;
use std::sync::Arc;

use horizon::GameEngine;
use horizon::ui::platform::{InjectableDialogs, PlatformDialogs};
use horizon_input::{InputEvent, Key, Modifiers};
use horizon_text::TextPosition;
use horizon_ui::Action;
use horizon_ui::commands::{KeyChord, KeyStroke, MenuModel, parse_chord};
use horizon_ui::menus::MenuBar;

use crate::HexApp;
use crate::app::args::LaunchOptions;
use crate::app::commands::{
    CommandContext, CommandOutcome, CommandRouter, is_command_available, resolve_command_action,
};
use crate::app::typing_tests::Window;
use crate::bridge::AppAction;
use crate::settings::{VISUAL_STUDIO_EXTRAS, VISUAL_STUDIO_LAYER};

/// Several lines, so that a key which moves, indents or removes something shows it.
const TEXT: &str = "fn main() {\n    one(1);\n    two(2);\n    three(3);\n}\n";

/// A window with a file open and the keyboard in it.
fn with_a_file(name: &str) -> (Window, std::path::PathBuf) {
    let folder = std::env::temp_dir().join(format!("hex-keys-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&folder);
    let project = folder.join("project");
    fs::create_dir_all(&project).expect("a temporary folder");
    let file = project.join("main.rs");
    fs::write(&file, TEXT).expect("a file");
    let mut app = HexApp::new(LaunchOptions::default());
    app.test_data_dir = Some(folder.join("data"));
    let mut window = Window(GameEngine::new(Default::default()));
    window.0.set_scene(app);
    window.frame();
    let app = window.0.top_scene_mut::<HexApp>().expect("the app");
    app.open_folder(project);
    app.open_file_at(file, None, None);
    window.frame();
    window.frame();
    window.click(800.0, 300.0);
    (window, folder)
}

fn app(window: &mut Window) -> &mut HexApp {
    window.0.top_scene_mut::<HexApp>().expect("the app")
}

/// Presses a stroke like a person on this system does.
fn press(window: &mut Window, stroke: KeyStroke) {
    // macOS keeps these three with Command for itself.
    let control = matches!(stroke.key, Key::Space | Key::Tab | Key::GraveAccent);
    let mac = cfg!(target_os = "macos") && !control;
    window.0.push_input(InputEvent::Modifiers(Modifiers {
        control: stroke.control && !mac,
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
    ("preview.toggle", "F7 is the preview only in Markdown"),
];

/// The places the keyboard can be in, beside a file that is edited.
fn elsewhere() -> [CommandContext; 6] {
    let base = CommandContext {
        has_active_document: true,
        editor_focused: true,
        ..CommandContext::default()
    };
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
            ai_editing: true,
            ..base
        },
        CommandContext {
            macro_ready: true,
            ..base
        },
        CommandContext {
            designer_active: true,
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

/// The text and what is selected in it, with the caret in the middle of a word in the middle.
fn begin_again(window: &mut Window) {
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
    let in_a_mode = elsewhere()
        .into_iter()
        .any(|ctx| started_in(app, ctx, chord).as_ref() == Some(wanted));
    if in_a_mode {
        Ok(())
    } else {
        Err(format!("they start {heard:?}"))
    }
}

/// The entries with a shortcut in a menu and the ones below it.
fn entries_of(menu: &MenuModel, out: &mut Vec<(String, String, u64)>) {
    for item in &menu.items {
        if let Some(below) = &item.submenu {
            entries_of(below, out);
        } else if let Some(id) = item.id.filter(|_| !item.shortcut.is_empty()) {
            out.push((item.label.clone(), item.shortcut.clone(), id));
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
    let bar = app.ui.get_mut::<MenuBar>(id).expect("mounted");
    let models: Vec<_> = (0..).map_while(|at| bar.menu_mut(at).cloned()).collect();
    for menu in &models {
        entries_of(menu, &mut menus);
    }
    for (label, shortcut, id) in menus {
        let widget = app.shell_state.menus.widget_id().expect("a menu bar");
        let action = Action::Command(id);
        let Some(action) = app.shell_state.menus.handle_action(widget, &action) else {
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

/// Commands that start programs, ask the network or end the app.
const LEAVE_ALONE: &[&str] = &[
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
    "link.",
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
        if said.starts_with("Unknown command") || said.contains("has nothing to work on here") {
            nobody.push(command.id);
        }
        app.set_status("", false);
    }
    drop(window);
    let _ = fs::remove_dir_all(&folder);
    assert!(nobody.is_empty(), "{nobody:?}");
}
