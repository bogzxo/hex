//! Extensions that are a project of HIDL, in a real window: what they do with a text, a menu, a setting and the time.

use std::fs;
use std::path::Path;
use std::time::{Duration, Instant};

use horizon::ui::controls::TextBox;
use horizon::ui::palette::CommandPalette;
use horizon_hidl::Value;
use horizon_input::Key;
use horizon_text::TextPosition;
use horizon_ui::settings::DiskStorage;

use crate::HexApp;
use crate::app::shortcut_tests::{app, with_a_file};
use crate::app::tab_tests::tap;
use crate::app::typing_tests::Window;
use crate::bridge::AppAction;
use crate::extensions::{ExtensionNotice, ExtensionSource};
use crate::settings::{load_from, save_to};

const NEW: [&str; 6] = ["emmet", "hello_dolly", "pretty_json", "snippets", "text_tools", "todo"];

/// A window with a file on screen, in which every extension that comes with Hex has started.
fn with_extensions(name: &str, file: &str, text: &str) -> (Window, std::path::PathBuf) {
    let (mut window, folder) = with_a_file(name);
    until(&mut window, |app| app.extensions_state.starting.is_none() && app.extensions.get("todo").is_some());
    let path = folder.join("project").join(file);
    fs::write(&path, text).unwrap();
    app(&mut window).open_file_at(path, None, None);
    for _ in 0..3 {
        window.frame();
    }
    (window, folder)
}

/// What the extensions have to say in the status bar.
fn notes(app: &HexApp) -> String {
    let mut notes = String::new();
    app.extensions_write_notes(&mut notes);
    notes
}

fn until(window: &mut Window, done: impl Fn(&mut HexApp) -> bool) {
    let end = Instant::now() + Duration::from_secs(60);
    while !done(app(window)) {
        assert!(Instant::now() < end, "it takes too long");
        std::thread::sleep(Duration::from_millis(5));
        window.frame();
    }
}

/// An extension of the user with these files, trusted and started.
fn made(window: &mut Window, folder: &Path, id: &str, settings: &str, script: &str) -> Result<(), String> {
    let root = folder.join("extensions");
    let own = root.join(id);
    fs::create_dir_all(&own).unwrap();
    let project = format!(
        "project {{\n    name: \"{id}\",\n    namespace: Made,\n    version: 1.0.0,\n    entry: Made.main,\n    \
         extension: {{\n        about: \"Made by a test.\",\n        settings: {{ {settings} }},\n    }},\n}}\n"
    );
    fs::write(own.join("project.hor"), project).unwrap();
    fs::write(own.join("main.hor"), format!("namespace Made;\n{script}\n")).unwrap();
    let app = app(window);
    app.extensions.discover_folder(&root, ExtensionSource::User);
    app.sync_extensions_snapshot();
    let look = app.extensions.look_at(id).map_err(|error| error.to_string())?;
    let started = app.extensions.trust(look).map_err(|error| error.to_string());
    app.drain_extension_effects();
    started
}

fn command(window: &mut Window, id: &str, name: &str) {
    app(window).dispatch(AppAction::RunCommand(format!("ext:{id}:{name}")));
    window.frame();
}

fn caret(window: &mut Window) -> (usize, usize) {
    let at = app(window).with_mounted_editor(|editor| editor.document().caret()).unwrap();
    (at.line, at.column)
}

fn put_caret(window: &mut Window, line: usize, column: usize) {
    let at = TextPosition::new(line, column);
    app(window).with_mounted_editor(|editor| editor.document_mut().move_to(at, false)).unwrap();
    window.frame();
}

fn mistakes(app: &HexApp) -> Vec<String> {
    let notices = app.extensions_state.notices().iter();
    let wrong = notices.filter_map(|notice| match notice {
        ExtensionNotice::Notify { extension_id, text, is_error: true, .. } => Some(format!("{extension_id}: {text}")),
        _ => None,
    });
    wrong.collect()
}

#[test]
fn the_extensions_that_come_with_hex_all_run() {
    // One that is added later is started here too. `move_editor` has the older form, a test in `runtime.rs` loads it.
    let own = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/extensions");
    let folders = fs::read_dir(own).unwrap().map(|entry| entry.unwrap().path());
    let mut names: Vec<_> = folders.filter(|folder| folder.join("project.hor").is_file()).collect();
    names.sort_unstable();
    let names: Vec<_> = names.iter().map(|folder| folder.file_name().unwrap().to_str().unwrap()).collect();
    assert_eq!(names, NEW);

    let (mut window, folder) = with_extensions("ext-run", "a.txt", "one\n");
    let app = app(&mut window);
    for id in NEW {
        let it = app.extensions.get(id).unwrap();
        assert!(it.is_active(), "{id}: {:?}", it.failed);
        assert!(!it.commands().is_empty(), "{id} has commands");
    }
    assert_eq!(mistakes(app), [""; 0]);
    let greeting = notes(app);
    assert!(!greeting.is_empty(), "there is a greeting");
    let shown = |window: &mut Window| -> Vec<String> {
        let app = self::app(window);
        let bar = app.status_bar.and_then(|id| app.ui.get::<horizon_ui::panels::StatusBar>(id)).unwrap();
        bar.items().iter().map(|item| item.text.clone()).collect()
    };
    window.frame();
    assert!(shown(&mut window).contains(&greeting), "and the status bar has it");
    self::app(&mut window).extensions.set_enabled("hello_dolly", false).unwrap();
    window.frame();
    assert!(!shown(&mut window).contains(&greeting), "until the extension is off");
    let _ = fs::remove_dir_all(folder);
}

#[test]
fn tab_writes_out_an_abbreviation_and_one_undo_takes_it_back() {
    let (mut window, folder) = with_extensions("ext-tab", "a.html", "");
    window.types("ul>li*2");
    let before = window.text();
    tap(&mut window, Key::Tab);
    let written = window.text();
    assert!(written.starts_with("<ul>") && written.matches("<li>").count() == 2, "{written}");
    app(&mut window).dispatch(AppAction::Undo);
    window.frame();
    assert_eq!(window.text(), before);

    // Where nothing is to be written out Tab is the indent that it always was, and with Shift the way back.
    app(&mut window).with_mounted_editor(|editor| editor.document_mut().replace("x y")).unwrap();
    put_caret(&mut window, 0, 0);
    tap(&mut window, Key::Tab);
    assert!(window.text().starts_with([' ', '\t']), "{:?}", window.text());
    let _ = fs::remove_dir_all(folder);
}

/// A box in front has the key for itself. The text behind it stays as it is.
#[test]
fn tab_in_a_box_does_nothing_to_the_text() {
    let (mut window, folder) = with_extensions("ext-tab-box", "a.html", "");
    window.types("ul>li");
    let before = window.text();
    made(&mut window, &folder, "asks", "", "@command(\"Ask\")\nfunc ask() { hex.prompt(\"Name\"); }\nfunc main() {}")
        .unwrap();
    command(&mut window, "asks", "Ask");
    window.frame();
    assert!(app(&mut window).ui.focused().is_some());
    tap(&mut window, Key::Tab);
    assert_eq!(window.text(), before);
    let _ = fs::remove_dir_all(folder);
}

#[test]
fn a_snippet_goes_from_place_to_place() {
    let (mut window, folder) = with_extensions("ext-snippet", "a.js", "");
    window.types("fn");
    app(&mut window).with_mounted_editor(|editor| editor.services_mut().close_completions()).unwrap();
    tap(&mut window, Key::Tab);
    let written = window.text();
    assert!(written.contains("function"), "{written}");
    window.types("go");
    assert!(window.text().contains("function go"), "{}", window.text());
    let at = caret(&mut window);
    tap(&mut window, Key::Tab);
    assert_ne!(caret(&mut window), at, "it goes on to the arguments");
    assert_eq!(window.text().matches("    ").count(), written.matches("    ").count(), "and indents nothing");
    let _ = fs::remove_dir_all(folder);
}

#[test]
fn a_menu_is_picked_from_or_left() {
    let text = "// TODO: first\nlet ü = 1; // FIXME second\n";
    let (mut window, folder) = with_extensions("ext-menu", "a.rs", text);
    command(&mut window, "todo", "Go to TODO...");
    window.frame();
    let hex = app(&mut window);
    let list = hex.dawn_picker_widget().expect("the menu is there");
    let says = hex.ui.get::<CommandPalette>(list).expect("a list").foot_says();
    assert!(says.ends_with(", an extension"), "{says}");
    tap(&mut window, Key::Escape);
    window.frame();
    assert!(!app(&mut window).dawn_picker_open());
    assert_eq!(caret(&mut window), (0, 0), "Escape goes nowhere");

    command(&mut window, "todo", "Go to TODO...");
    window.frame();
    tap(&mut window, Key::Down);
    tap(&mut window, Key::Enter);
    window.frame();
    // The column is counted in letters by the script and in bytes by the text.
    assert_eq!(caret(&mut window), (1, "let ü = 1; // ".len()));
    assert_eq!(mistakes(app(&mut window)), [""; 0]);
    let _ = fs::remove_dir_all(folder);
}

#[test]
fn a_question_is_answered_or_given_up() {
    let (mut window, folder) = with_extensions("ext-ask", "a.txt", "");
    let script = "@command(\"Ask\")\nfunc ask() {\n    let name = await hex.prompt(\"Name\", message: \"Whose?\", value: \"me\");\n    \
                  hex.replace({ line: 1, column: 1 }, { line: 1, column: 1 }, name ?? \"nobody\");\n}\nfunc main() {}";
    made(&mut window, &folder, "asks", "", script).unwrap();
    command(&mut window, "asks", "Ask");
    window.frame();
    let input = app(&mut window).ui.focused().unwrap();
    assert_eq!(app(&mut window).ui.get::<TextBox>(input).unwrap().text(), "me");
    // It says that it isn't a question of Hex.
    let tree = format!("{:?}", app(&mut window).ui.access_tree());
    assert!(tree.contains(", an extension."), "{tree}");
    // What stands there is selected, so typing replaces it.
    window.types("Zoë");
    tap(&mut window, Key::Enter);
    window.frame();
    assert_eq!(window.text(), "Zoë");

    command(&mut window, "asks", "Ask");
    window.frame();
    tap(&mut window, Key::Escape);
    window.frame();
    assert_eq!(window.text(), "nobodyZoë");
    let _ = fs::remove_dir_all(folder);
}

#[test]
fn what_one_function_changes_is_one_step_to_undo() {
    let (mut window, folder) = with_extensions("ext-undo", "a.txt", "aé\nb\n");
    let script = "@command(\"Mark\")\nfunc mark() {\n    hex.replace({ line: 1, column: 3 }, { line: 1, column: 3 }, \"!\");\n    \
                  let first = (hex.lines() ?? [\"\"])[0];\n    \
                  hex.replace({ line: 2, column: 1 }, { line: 2, column: 2 }, first);\n}\nfunc main() {}";
    made(&mut window, &folder, "marks", "", script).unwrap();
    command(&mut window, "marks", "Mark");
    // The second change has read what the first had written.
    assert_eq!(window.text(), "aé!\naé!\n");
    app(&mut window).dispatch(AppAction::Undo);
    window.frame();
    assert_eq!(window.text(), "aé\nb\n");
    let _ = fs::remove_dir_all(folder);
}

#[test]
fn a_script_that_never_ends_is_stopped_and_the_others_go_on() {
    let (mut window, folder) = with_extensions("ext-endless", "a.txt", "b\na\n");
    let script = "@command(\"Hang\")\nfunc hang() { var n = 0; while true { n += 1; } }\n\
                  @command(\"Write\")\nfunc put() { hex.replace({ line: 1, column: 1 }, { line: 1, column: 1 }, \"x\"); }\n\
                  func main() {}";
    made(&mut window, &folder, "hangs", "", script).unwrap();
    let began = Instant::now();
    command(&mut window, "hangs", "Hang");
    assert!(began.elapsed() < Duration::from_secs(10), "{:?}", began.elapsed());
    let wrong = mistakes(app(&mut window));
    assert!(wrong.len() == 1 && wrong[0].contains(": main.hor, line ") && wrong[0].contains("exceeding the time limit"), "{wrong:?}");
    // It is no reason to end all of the extension.
    command(&mut window, "hangs", "Write");
    assert_eq!(window.text(), "xb\na\n");
    let _ = fs::remove_dir_all(folder);
}

#[test]
fn a_mistake_in_a_script_stands_in_problems_until_it_is_repaired() {
    let (mut window, folder) = with_extensions("ext-wrong", "a.txt", "");
    let refused = made(&mut window, &folder, "wrong", "", "func main() {\n    hex.say(1);\n}").unwrap_err();
    assert!(refused.contains("main.hor, line 3"), "{refused}");
    let found = app(&mut window).extension_diagnostics();
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!((&found[0].path, found[0].line), (&folder.join("extensions/wrong/main.hor"), 2));
    assert!(app(&mut window).extensions.get("wrong").unwrap().failed.is_some());

    // The files are read again when it is started again.
    made(&mut window, &folder, "wrong", "", "func main() {\n    hex.say(\"1\");\n}").unwrap();
    assert_eq!(app(&mut window).extension_diagnostics(), []);
    let _ = fs::remove_dir_all(folder);
}

/// A `project.hor` that can't be read is listed with its mistake, it isn't just missing.
#[test]
fn an_extension_with_a_wrong_project_file_is_listed() {
    let folder = tempfile::tempdir().unwrap();
    let own = folder.path().join("broken");
    fs::create_dir_all(&own).unwrap();
    fs::write(own.join("project.hor"), "project {\n    name: \"Broken\",\n    extension: {\n        abuot: \"x\",\n    },\n}\n")
        .unwrap();
    let game = folder.path().join("game");
    fs::create_dir_all(&game).unwrap();
    fs::write(game.join("project.hor"), "project {\n    name: \"Game\",\n    namespace: Game,\n    version: 1.0.0,\n}\n").unwrap();
    let mut extensions = crate::extensions::Extensions::new();
    assert_eq!(extensions.discover_folder(folder.path(), ExtensionSource::User), 1, "a game is no extension");
    let failed = extensions.get("broken").unwrap().failed.clone().unwrap();
    assert!(failed.contains("line 4"), "{failed}");
}

const COUNTS: &str = "loud: { title: \"Loud\", about: \"x\", default: false }, times: { title: \"Times\", about: \"x\", default: 0 }";

#[test]
fn a_setting_goes_both_ways_and_is_kept() {
    let (mut window, folder) = with_extensions("ext-setting", "a.txt", "");
    let script = "@command(\"Count\")\nfunc count() { hex.set_setting(\"times\", settings.times + 1); }\n\
                  func main() { hex.on_setting((name) => hex.title_note($\"{name} {settings.loud} {settings.times}\")); }";
    made(&mut window, &folder, "counts", COUNTS, script).unwrap();
    let app_ = app(&mut window);
    app_.preferences_sync_extension_settings();
    let schema = app_.settings.borrow().extension_schema.clone();
    assert!(schema.iter().any(|group| group.id == "counts" && group.settings.len() == 2), "it has its rows");
    assert!(schema.iter().any(|group| group.id == "todo"), "and so have the others");

    // From the Settings window to the script.
    let own = [("loud".to_owned(), Value::Bool(true))].into();
    app_.settings.borrow_mut().extension_settings.insert("counts".to_owned(), own);
    app_.preferences_sync_extension_settings();
    assert!(notes(app_).contains("loud true 0"));

    // And from the script into the settings, beside what was there.
    command(&mut window, "counts", "Count");
    let app_ = app(&mut window);
    app_.preferences_sync_extension_settings();
    assert!(notes(app_).contains("times true 1"));
    let kept = app_.settings.borrow().extension_settings["counts"].clone();
    assert_eq!(kept.into_iter().collect::<Vec<_>>(), [
        ("loud".to_owned(), Value::Bool(true)),
        ("times".to_owned(), Value::Number(1.0)),
    ]);

    // Back at its default nothing is kept of it.
    app_.settings.borrow_mut().extension_settings.clear();
    app_.preferences_sync_extension_settings();
    assert_eq!(app_.extensions.setting_value("counts", "loud"), Some(Value::Bool(false)));
    let _ = fs::remove_dir_all(folder);
}

/// The list of what is to do starts last, some frames after the file is on screen.
#[test]
fn a_file_opened_before_the_extensions_run_is_told_to_them_afterwards() {
    let folder = std::env::temp_dir().join(format!("hex-ext-early-{}", std::process::id()));
    let _ = fs::remove_dir_all(&folder);
    fs::create_dir_all(&folder).unwrap();
    let file = folder.join("early.txt");
    fs::write(&file, "one\nTODO: two\n").unwrap();
    let mut hex = HexApp::new(Default::default());
    hex.test_data_dir = Some(folder.join("data"));
    let mut window = Window(horizon::GameEngine::new(Default::default()));
    window.0.set_scene(hex);
    window.frame();
    let app_ = app(&mut window);
    let own = [("in_problems".to_owned(), Value::Bool(true))].into();
    app_.settings.borrow_mut().extension_settings.insert("todo".to_owned(), own);
    app_.open_file_at(file, None, None);
    assert!(app_.extensions.get("todo").is_none_or(|it| !it.is_active()), "it runs, and this test says nothing");
    let runs = |app: &mut HexApp| app.extensions_state.starting.is_none() && app.extensions.get("todo").is_some();
    until(&mut window, runs);
    for _ in 0..3 {
        window.frame();
    }
    let found = app(&mut window).extension_diagnostics();
    assert_eq!(found.len(), 1, "without a key and without a save, {found:?}");
    assert!(found[0].message.contains("TODO: two") && found[0].path.ends_with("early.txt"), "{found:?}");
    window.types("FIXME: first ");
    until(&mut window, |app| app.extension_diagnostics().len() == 2);
    let _ = fs::remove_dir_all(folder);
}

#[test]
fn an_extension_that_is_switched_off_stays_off() {
    let (mut window, folder) = with_extensions("ext-off", "a.txt", "");
    let app_ = app(&mut window);
    app_.extensions.set_enabled("todo", false).unwrap();
    app_.preferences_sync_extension_settings();
    assert!(app_.settings.borrow().disabled_extensions.contains("todo"));

    // Another Hex with these settings doesn't start it.
    let mut next = HexApp::new(Default::default());
    next.settings.borrow_mut().disabled_extensions.insert("todo".to_owned());
    next.extensions_restore();
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/extensions");
    next.discover_extensions(Some(&root), None);
    assert!(!next.extensions.get("todo").unwrap().enabled);
    assert!(next.extensions.get("emmet").unwrap().enabled);

    // Switched on in the settings, it runs again.
    let app_ = app(&mut window);
    app_.settings.borrow_mut().disabled_extensions.clear();
    app_.preferences_sync_extension_settings();
    assert!(app_.extensions.get("todo").unwrap().is_active());
    let _ = fs::remove_dir_all(folder);
}

/// A profile can hold settings of an extension that this Hex doesn't have, one that was taken out or belongs to another
/// Hex. Nothing is said about them, and they are still in the file after it was saved.
#[test]
fn settings_of_an_extension_that_is_not_there_stay_in_the_file() {
    let (mut window, folder) = with_extensions("ext-gone", "a.txt", "");
    let file = folder.join("gone-settings.hor");
    let text = "let editor = { disabled_extensions: [\"codex\"] };\n\
                let extensions = { claude_code: { program: \"mine\", ask: true } };\n";
    fs::write(&file, text).unwrap();
    let read = load_from(&DiskStorage, &file);
    assert_eq!(read.load_error, None);
    let app_ = app(&mut window);
    for id in ["antigravity", "claude_code", "codex"] {
        assert!(app_.extensions.get(id).is_none(), "{id}");
    }
    app_.settings.borrow_mut().extension_settings = read.settings.extension_settings;
    app_.settings.borrow_mut().disabled_extensions = read.settings.disabled_extensions;
    app_.preferences_sync_extension_settings();
    assert!(!app_.status_info().message_is_error, "{}", app_.status_info().message);

    // One change, so that the file is written at all.
    app_.settings.borrow_mut().tab_size = 7;
    save_to(&DiskStorage, &file, &app_.settings.borrow()).unwrap();
    let kept = load_from(&DiskStorage, &file).settings;
    assert_eq!(kept.tab_size, 7);
    assert_eq!(kept.extension_settings["claude_code"].clone().into_iter().collect::<Vec<_>>(), [
        ("ask".to_owned(), Value::Bool(true)),
        ("program".to_owned(), Value::String("mine".into())),
    ]);
    assert!(kept.disabled_extensions.contains("codex"));
    let _ = fs::remove_dir_all(folder);
}

/// Who listens for a change isn't called for every key, but hears of the last one.
#[test]
fn typing_is_told_when_it_rests() {
    let (mut window, folder) = with_extensions("ext-typing", "a.txt", "");
    let script = "private var calls = 0;\nfunc main() {\n    hex.on_change((file) => {\n        calls += 1;\n        \
                  hex.title_note($\"{calls} {(hex.lines() ?? [\"\"])[0]}\");\n    });\n}";
    made(&mut window, &folder, "hears", "", script).unwrap();
    let note = |app: &HexApp| app.extensions_state.title_notes.get("hears").cloned();
    window.types("abcdef");
    until(&mut window, |app| note(app).is_some_and(|note| note.ends_with("abcdef")));
    let calls = note(app(&mut window)).unwrap();
    let calls: u32 = calls.split(' ').next().unwrap().parse().unwrap();
    assert!(calls < 6, "{calls} calls for 6 letters");
    assert!(app(&mut window).extensions.next_due().is_none_or(|due| due > Instant::now()), "nothing is left to do");
    let _ = fs::remove_dir_all(folder);
}

#[test]
fn time_goes_on_in_a_script() {
    let (mut window, folder) = with_extensions("ext-time", "a.txt", "");
    let script = "func main() {\n    hex.after(100ms, () => {\n        await 100ms;\n        hex.title_note(\"later\");\n    });\n}";
    made(&mut window, &folder, "waits", "", script).unwrap();
    assert!(app(&mut window).extensions.next_due().is_some(), "the window is woken for it");
    until(&mut window, |app| app.extensions_state.title_notes.get("waits").is_some_and(|note| note == "later"));
    let _ = fs::remove_dir_all(folder);
}

/// An extension reaches its own folder, the one for what it keeps and the folder that is open, and nothing else.
#[test]
fn files_elsewhere_are_out_of_reach() {
    let (mut window, folder) = with_extensions("ext-files", "a.txt", "");
    fs::write(folder.join("secret.txt"), "secret").unwrap();
    let outside = folder.join("secret.txt").to_string_lossy().replace('\\', "/");
    let script = format!(
        "@command(\"Keep\")\nfunc keep_one() {{ hex.write($\"{{hex.kept_folder()}}/one.txt\", \"kept\"); }}\n\
         @command(\"Peek\")\nfunc peek() {{ hex.title_note(hex.read(\"{outside}\") ?? \"nothing\"); }}\nfunc main() {{}}"
    );
    made(&mut window, &folder, "files", "", &script).unwrap();
    command(&mut window, "files", "Keep");
    assert_eq!(fs::read_to_string(folder.join("data/extension_files/files/one.txt")).unwrap(), "kept");
    command(&mut window, "files", "Peek");
    let app = app(&mut window);
    assert_eq!(app.extensions_state.title_notes.get("files"), None);
    assert_eq!(mistakes(app).len(), 1, "{:?}", mistakes(app));
    let _ = fs::remove_dir_all(folder);
}
