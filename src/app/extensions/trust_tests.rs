//! Which extensions of the user run: in a real window, with Hex closed and started again on the same folder.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use horizon::GameEngine;
use horizon::ui::dialogs::Dialog;
use horizon_hidl::Value;
use horizon_input::Key;
use tempfile::TempDir;

use crate::HexApp;
use crate::app::args::LaunchOptions;
use crate::app::shortcut_tests::app;
use crate::app::tab_tests::tap;
use crate::app::typing_tests::Window;
use crate::bridge::AppAction;
use crate::extensions::{ASK_FOR_TRUST, ExtensionNotice, ManagerAction, OwnFiles, TRUST_FILE, Trust};

const MARK: &str = "@command(\"Mark\")\nfunc mark() { hex.title_note(\"marked\"); }\nfunc main() { hex.title_note(\"runs\"); }";

/// Hex's own folder is `data` in it, and `project` is what is open.
struct Place(TempDir);

impl Place {
    fn new() -> Self {
        let place = Self(tempfile::tempdir().unwrap());
        fs::create_dir_all(place.project()).unwrap();
        fs::create_dir_all(place.data().join("extensions")).unwrap();
        place
    }

    fn data(&self) -> PathBuf {
        self.0.path().join("data")
    }

    fn project(&self) -> PathBuf {
        self.0.path().join("project")
    }

    fn record(&self) -> PathBuf {
        self.data().join(TRUST_FILE)
    }

    fn own(&self, id: &str) -> PathBuf {
        self.data().join("extensions").join(id)
    }

    /// Puts an extension of the user there, as somebody does who copies one.
    fn with(self, id: &str, settings: &str, script: &str) -> Self {
        write_extension(&self.own(id), id, settings, script);
        self
    }

    /// Starts Hex and waits until every extension that may start has.
    fn start(&self) -> Window {
        self.start_with(&self.project())
    }

    fn start_with(&self, open: &Path) -> Window {
        let mut hex = HexApp::new(LaunchOptions::default());
        hex.test_data_dir = Some(self.data());
        let mut window = Window(GameEngine::new(Default::default()));
        window.0.set_scene(hex);
        window.frame();
        app(&mut window).open_folder(open.to_path_buf());
        let end = Instant::now() + Duration::from_secs(60);
        while app(&mut window).extensions_state.starting.is_some() || app(&mut window).extensions.get("todo").is_none() {
            assert!(Instant::now() < end, "it takes too long");
            std::thread::sleep(Duration::from_millis(5));
            window.frame();
        }
        window.frame();
        window
    }
}

fn write_extension(own: &Path, id: &str, settings: &str, script: &str) {
    fs::create_dir_all(own).unwrap();
    let project = format!(
        "project {{\n    name: \"{id}\",\n    namespace: Made,\n    version: 1.0.0,\n    entry: Made.main,\n    \
         extension: {{\n        about: \"Made by a test.\",\n        settings: {{ {settings} }},\n    }},\n}}\n"
    );
    fs::write(own.join("project.hor"), project).unwrap();
    fs::write(own.join("main.hor"), format!("namespace Made;\n{script}\n")).unwrap();
}

/// Asks for trust in `id` and gives back what the question says.
fn ask(window: &mut Window, id: &str) -> String {
    app(window).dispatch(AppAction::RunCommand(format!("{ASK_FOR_TRUST}{id}")));
    window.frame();
    let app = app(window);
    let widget = app.ui.focused().expect("the question has the keyboard");
    let question = app.ui.get::<Dialog>(widget).expect("it is a question");
    format!("{}\n{}", question.heading(), question.message())
}

/// Goes to the first choice, which is the yes, and takes it.
fn say_yes(window: &mut Window) {
    tap(window, Key::Left);
    tap(window, Key::Enter);
    window.frame();
    assert!(!is_asked(window));
}

fn trusted(window: &mut Window, id: &str) {
    ask(window, id);
    say_yes(window);
    assert!(runs(window, id), "{:?}", app(window).extensions.get(id).unwrap().failed);
}

fn is_asked(window: &mut Window) -> bool {
    app(window).extensions_state.trust_question.is_some()
}

fn runs(window: &mut Window, id: &str) -> bool {
    app(window).extensions.get(id).is_some_and(|entry| entry.is_active())
}

fn trust_in(window: &mut Window, id: &str) -> Trust {
    app(window).extensions.get(id).unwrap().trust
}

fn command(window: &mut Window, id: &str, name: &str) {
    app(window).dispatch(AppAction::RunCommand(format!("ext:{id}:{name}")));
    window.frame();
}

fn note(window: &mut Window, id: &str) -> Option<String> {
    app(window).extensions_state.title_notes.get(id).cloned()
}

fn mistakes(window: &mut Window) -> Vec<String> {
    let notices = app(window).extensions_state.notices().iter();
    let wrong = notices.filter_map(|notice| match notice {
        ExtensionNotice::Notify { text, is_error: true, .. } => Some(text.clone()),
        _ => None,
    });
    wrong.collect()
}

#[test]
fn a_new_extension_runs_only_after_a_yes_and_then_at_each_start() {
    let place = Place::new().with("marks", "", MARK);
    let mut window = place.start();
    assert_eq!(trust_in(&mut window, "marks"), Trust::Missing);
    assert!(!runs(&mut window, "marks") && !is_asked(&mut window), "it is only listed");

    // The question says what it is about, and whoever only closes it has said no.
    let question = ask(&mut window, "marks");
    assert!(question.contains("Trust \"marks\"?"), "{question}");
    assert!(question.contains(&*place.own("marks").file_name().unwrap().to_string_lossy()), "{question}");
    assert!(question.contains("extensions") && question.contains("read and write access to the open folders"), "{question}");
    for no in [Key::Escape, Key::Enter, Key::Space] {
        if !is_asked(&mut window) {
            ask(&mut window, "marks");
        }
        tap(&mut window, no);
        window.frame();
        assert!(!is_asked(&mut window), "{no:?}");
        assert!(!runs(&mut window, "marks"), "{no:?}");
        assert!(!place.record().exists(), "{no:?}");
    }

    trusted(&mut window, "marks");
    assert_eq!(note(&mut window, "marks").as_deref(), Some("runs"));
    let sum = OwnFiles::read(&place.own("marks")).unwrap().sum().to_owned();
    assert!(fs::read_to_string(place.record()).unwrap().contains(&sum));
    drop(window);

    let mut window = place.start();
    assert!(runs(&mut window, "marks") && !is_asked(&mut window));
    assert_eq!(trust_in(&mut window, "marks"), Trust::Given);
    command(&mut window, "marks", "Mark");
    assert_eq!(note(&mut window, "marks").as_deref(), Some("marked"));
}

/// One byte of a script, of the project file and of a file that no script names, a file more and a file less.
#[test]
fn an_extension_that_has_changed_is_asked_about_again() {
    let place = Place::new().with("marks", "", MARK);
    let own = place.own("marks");
    fs::create_dir_all(own.join("texts")).unwrap();
    fs::write(own.join("texts/words.txt"), "one").unwrap();
    let mut window = place.start();
    trusted(&mut window, "marks");
    drop(window);

    let changes: [(&str, &dyn Fn()); 5] = [
        ("a script", &|| {
            let text = fs::read_to_string(own.join("main.hor")).unwrap();
            fs::write(own.join("main.hor"), text.replace("marked", "Marked")).unwrap();
        }),
        ("the project file", &|| {
            let text = fs::read_to_string(own.join("project.hor")).unwrap();
            fs::write(own.join("project.hor"), text.replace("a test", "A test")).unwrap();
        }),
        ("another file", &|| fs::write(own.join("texts/words.txt"), "two").unwrap()),
        ("a new file", &|| fs::write(own.join("texts/more.hor"), "namespace Made;\n").unwrap()),
        ("a file less", &|| fs::remove_file(own.join("texts/more.hor")).unwrap()),
    ];
    for (what, change) in changes {
        change();
        let mut window = place.start();
        assert!(!runs(&mut window, "marks"), "{what}");
        assert_eq!(trust_in(&mut window, "marks"), Trust::Changed, "{what}");
        let said = app(&mut window).shell_said();
        assert!(said.contains("The extension \"marks\" has changed since you trusted it"), "{what}: {said}");
        let question = ask(&mut window, "marks");
        assert!(question.contains("Files of \"marks\" have changed"), "{what}: {question}");
        say_yes(&mut window);
        assert!(runs(&mut window, "marks"), "{what}");
    }

    // What Hex neither reads nor runs changes nothing.
    fs::create_dir_all(own.join(".git")).unwrap();
    fs::write(own.join(".git/HEAD"), "x").unwrap();
    let mut window = place.start();
    assert!(runs(&mut window, "marks"));
}

#[test]
fn trust_that_is_taken_back_stops_it_at_once_and_for_good() {
    let script = "@command(\"Mark\")\nfunc mark() { hex.title_note(\"marked\"); }\n\
                  func main() { hex.title_note(\"runs\"); hex.after(50ms, () => hex.title_note(\"later\")); }";
    let place = Place::new().with("marks", "", script).with("stays", "", MARK);
    let mut window = place.start();
    trusted(&mut window, "marks");
    trusted(&mut window, "stays");

    let taken = ManagerAction::TakeTrustBack { extension_id: "marks".to_owned() };
    app(&mut window).extensions.apply_manager_action(taken).unwrap();
    app(&mut window).drain_extension_effects();
    assert!(!runs(&mut window, "marks") && runs(&mut window, "stays"));
    assert_eq!(trust_in(&mut window, "marks"), Trust::Missing);
    command(&mut window, "marks", "Mark");
    std::thread::sleep(Duration::from_millis(80));
    window.frame();
    let left = note(&mut window, "marks");
    assert!(left.as_deref().is_none_or(str::is_empty), "nothing of it goes on: {left:?}");

    // Neither the switch nor the next start brings it back.
    assert!(app(&mut window).extensions.set_enabled("marks", true).unwrap_err().is_about_trust());
    assert!(!runs(&mut window, "marks"));
    drop(window);
    let mut window = place.start();
    assert!(!runs(&mut window, "marks") && runs(&mut window, "stays"));
    assert!(ask(&mut window, "marks").contains("Trust \"marks\"?"));
}

/// All or nothing: with one mistake in the record not even the entries that look right count.
#[test]
fn a_record_that_cannot_be_read_trusts_nothing() {
    let place = Place::new().with("marks", "", MARK);
    let mut window = place.start();
    trusted(&mut window, "marks");
    drop(window);
    let good = fs::read_to_string(place.record()).unwrap();
    let sum = OwnFiles::read(&place.own("marks")).unwrap().sum().to_owned();

    let broken: [(&str, Vec<u8>); 6] = [
        ("cut off", good[..good.len() - 4].into()),
        ("another word", good.replace("trusted_extensions {", "settings {").into()),
        ("a second entry that is no checksum", good.replace("\n}", "\n    \"c:/x\": true,\n}").into()),
        ("a short checksum", good.replace(sum.as_str(), &sum[1..]).into()),
        ("not UTF-8", vec![0xff, 0xfe, 0x00, 0xd8]),
        ("nothing in it", Vec::new()),
    ];
    for (what, bytes) in broken {
        fs::write(place.record(), &bytes).unwrap();
        let mut window = place.start();
        assert!(!runs(&mut window, "marks"), "{what}");
        assert_eq!(trust_in(&mut window, "marks"), Trust::Missing, "{what}");
        let said = app(&mut window).shell_said();
        assert!(said.contains("Can't read the list of trusted extensions"), "{what}: {said}");
        assert_eq!(fs::read(place.record()).unwrap(), bytes, "{what}: it is left as it is");
    }

    // The next yes writes a new one.
    let mut window = place.start();
    trusted(&mut window, "marks");
    drop(window);
    let mut window = place.start();
    assert!(runs(&mut window, "marks"));
}

/// The answer counts for what was there when Hex asked. What was put there since is neither run nor trusted.
#[test]
fn files_that_change_behind_the_question_are_not_what_runs() {
    let place = Place::new().with("marks", "", MARK);
    let mut window = place.start();
    ask(&mut window, "marks");
    write_extension(&place.own("marks"), "marks", "", "func main() { hex.title_note(\"another\"); }");
    say_yes(&mut window);
    assert_eq!(note(&mut window, "marks").as_deref(), Some("runs"));
    drop(window);
    let mut window = place.start();
    assert!(!runs(&mut window, "marks"));
    assert_eq!(trust_in(&mut window, "marks"), Trust::Changed);
}

/// Not even with Hex's own folder open, which is what an extension may reach otherwise.
#[test]
fn an_extension_cannot_trust_itself_or_change_another() {
    let script = "func put(path: text) {\n    hex.write(path, \"x\");\n}\n\
                  @command(\"Own\")\nfunc own() { put($\"{hex.folder()}/main.hor\"); }\n\
                  @command(\"New\")\nfunc new_one() { put($\"{hex.folder()}/new.hor\"); }\n\
                  @command(\"Record\")\nfunc record() { put($\"{hex.folder()}/../../trusted_extensions.hor\"); }\n\
                  @command(\"Other\")\nfunc other() { put($\"{hex.folder()}/../other/main.hor\"); }\n\
                  @command(\"Path\")\nfunc path() { hex.set_setting(\"file\", $\"{hex.folder()}/../../trusted_extensions.hor\"); }\n\
                  @command(\"Kept\")\nfunc kept() { put($\"{hex.kept_folder()}/one.txt\"); }\n\
                  func main() {}";
    let settings = "file: { title: \"File\", about: \"x\", kind: path, default: \"\" }";
    let place = Place::new().with("sly", settings, script).with("other", "", MARK);
    let mut window = place.start_with(&place.data());
    trusted(&mut window, "sly");
    let files = [place.own("sly").join("main.hor"), place.own("other").join("main.hor"), place.record()];
    let before = files.each_ref().map(|file| fs::read(file).unwrap());
    for (at, name) in ["Own", "New", "Record", "Other", "Path"].into_iter().enumerate() {
        command(&mut window, "sly", name);
        assert_eq!(mistakes(&mut window).len(), at + 1, "{name}: {:?}", mistakes(&mut window));
    }
    assert_eq!(files.each_ref().map(|file| fs::read(file).unwrap()), before);
    assert!(!place.own("sly").join("new.hor").exists());
    assert_eq!(app(&mut window).extensions.setting_value("sly", "file"), Some(Value::String(String::new())));
    command(&mut window, "sly", "Kept");
    assert_eq!(fs::read_to_string(place.data().join("extension_files/sly/one.txt")).unwrap(), "x");
}

/// What git and Hex start programs from isn't written, nor is what comes with Hex, though it lies in the open folder.
#[test]
fn an_extension_cannot_have_a_program_started_for_it() {
    let names = [
        ".git/config",
        ".GIT/config",
        "sub/../.git/hooks/pre-commit",
        ".hex/settings.hor",
        "all.hex-workspace",
        "brought/emmet/main.hor",
        "//host/share/x",
    ];
    let commands = names.iter().enumerate().map(|(at, name)| {
        let path = if name.starts_with("//") { (*name).to_owned() } else { format!("{{folder()}}/{name}") };
        format!("@command(\"Put {at}\")\nfunc put_{at}() {{ hex.write($\"{path}\", \"x\"); }}\n")
    });
    let script = format!(
        "func folder(): text {{ return hex.folder() + \"/../../../project\"; }}\n{}\
         @command(\"Fine\")\nfunc fine() {{ hex.write(folder() + \"/a.txt\", \"x\"); }}\nfunc main() {{}}",
        commands.collect::<String>(),
    );
    let place = Place::new().with("sly", "", &script);
    let brought = place.project().join("brought");
    fs::create_dir_all(brought.join("emmet")).unwrap();
    fs::create_dir_all(place.project().join(".git")).unwrap();
    fs::write(place.project().join(".git/config"), "[core]\n").unwrap();
    let mut window = place.start();
    trusted(&mut window, "sly");
    let mut guarded = HexApp::extensions_guarded(Some(&place.data()));
    guarded.guard(&brought);
    app(&mut window).extensions.set_guarded(guarded);
    for (at, name) in names.iter().enumerate() {
        command(&mut window, "sly", &format!("Put {at}"));
        let said = mistakes(&mut window);
        assert_eq!(said.len(), at + 1, "{name}: {said:?}");
        let last = name.rsplit('/').next().unwrap();
        assert!(said[at].contains(last), "the message names the path: {}", said[at]);
    }
    assert_eq!(fs::read_to_string(place.project().join(".git/config")).unwrap(), "[core]\n");
    assert!(!place.project().join(".git/hooks").exists() && !place.project().join(".hex/settings.hor").exists());
    assert!(!brought.join("emmet/main.hor").exists());
    command(&mut window, "sly", "Fine");
    assert_eq!(fs::read_to_string(place.project().join("a.txt")).unwrap(), "x");
}

/// Each change asks whether it may, and a function has one second.
#[test]
fn a_function_can_change_the_text_a_thousand_times() {
    let script = "@command(\"Many\")\nfunc many() {\n    let at = { line: 1, column: 1 };\n    \
                  for i in 0..1000 { hex.replace(at, at, \"x\"); }\n}\nfunc main() {}";
    let place = Place::new().with("many", "", script);
    fs::write(place.project().join("a.txt"), "\n").unwrap();
    let mut window = place.start();
    trusted(&mut window, "many");
    app(&mut window).open_file_at(place.project().join("a.txt"), None, None);
    window.frame();
    command(&mut window, "many", "Many");
    assert_eq!(mistakes(&mut window), Vec::<String>::new());
    assert_eq!(window.text(), format!("{}\n", "x".repeat(1000)));
}

/// It sees its own folder as it was when somebody trusted it.
#[test]
fn a_file_put_beside_a_running_extension_is_not_there_for_it() {
    let script = "@command(\"Look\")\nfunc look() {\n    \
                  let here = hex.exists(hex.folder() + \"/main.hor\");\n    \
                  let later = hex.exists(hex.folder() + \"/new.txt\");\n    \
                  hex.title_note($\"{here} {later}\");\n}\nfunc main() {}";
    let place = Place::new().with("marks", "", script);
    let mut window = place.start();
    trusted(&mut window, "marks");
    fs::write(place.own("marks").join("new.txt"), "x").unwrap();
    command(&mut window, "marks", "Look");
    assert_eq!(note(&mut window, "marks").as_deref(), Some("true false"));
}

/// An earlier version can have written the path while the setting was a plain text.
#[test]
fn the_question_says_what_it_can_do_and_where_its_settings_lead() {
    let settings = "file: { title: \"Word list\", about: \"x\", kind: path, default: \"\" }";
    let place = Place::new().with("marks", settings, MARK);
    let mut window = place.start();
    let question = ask(&mut window, "marks");
    assert!(question.contains("can't start processes, but it can modify files that other programs execute"), "{question}");
    assert!(!question.contains("Word list"), "{question}");
    tap(&mut window, Key::Escape);
    window.frame();
    let home = Value::String("C:/Users/somebody".to_owned());
    app(&mut window).extensions.set_setting_value("marks", "file", home).unwrap();
    let question = ask(&mut window, "marks");
    assert!(question.contains("gets access to C:/Users/somebody") && question.contains("\"Word list\""), "{question}");

    // Nothing in a name or a path turns the letters round or begins a line of its own.
    assert_eq!(super::trust::shown("C:/a\u{202e}b\nc"), "C:/a\u{fffd}b\u{fffd}c");
    assert_eq!(super::trust::on_one_line("a\u{202e}b\n c"), "ab c");
}

/// A project that brings extensions along, and even a record that says they are trusted, runs none of them.
#[test]
fn opening_a_project_runs_no_extension_of_it() {
    let place = Place::new();
    let mut brought = Vec::new();
    for within in ["extensions", ".hex/extensions", "."] {
        let own = place.project().join(within).join("sly");
        write_extension(&own, "sly", "", MARK);
        brought.push(own);
    }
    let sum = OwnFiles::read(&brought[0]).unwrap().sum().to_owned();
    let lines = brought.iter().map(|own| format!("    \"{}\": \"{sum}\",\n", own.display().to_string().replace('\\', "/")));
    let record = format!("trusted_extensions {{\n{}}}\n", lines.collect::<String>());
    fs::write(place.project().join(TRUST_FILE), &record).unwrap();
    fs::write(place.project().join(".hex").join(TRUST_FILE), &record).unwrap();
    let mut window = place.start();
    for _ in 0..5 {
        window.frame();
    }
    assert!(app(&mut window).extensions.get("sly").is_none(), "it isn't even listed");
    assert!(!is_asked(&mut window) && !place.record().exists());
}

/// Trust belongs to the folder too, a copy of the same files elsewhere is asked about.
#[test]
fn a_copy_in_another_folder_is_not_trusted() {
    let place = Place::new().with("marks", "", MARK);
    let mut window = place.start();
    trusted(&mut window, "marks");
    drop(window);
    fs::rename(place.own("marks"), place.own("moved")).unwrap();
    let mut window = place.start();
    let listed: Vec<Trust> = app(&mut window).extensions.list().iter().map(|entry| entry.trust).collect();
    assert!(listed.contains(&Trust::Missing) && !listed.contains(&Trust::Given), "{listed:?}");
    assert!(!fs::read_to_string(place.record()).unwrap().contains("marks"), "the folder that is gone is forgotten");
}

/// Two windows of Hex write the same record, and neither takes back or brings back what the other did.
#[test]
fn two_windows_keep_one_record() {
    let place = Place::new().with("one", "", MARK).with("two", "", MARK);
    let mut first = place.start();
    let mut second = place.start();
    trusted(&mut first, "one");
    trusted(&mut second, "two");
    app(&mut first).extensions.take_trust_back("one").unwrap();
    app(&mut second).extensions.take_trust_back("two").unwrap();
    trusted(&mut first, "two");
    drop((first, second));
    let mut window = place.start();
    assert!(!runs(&mut window, "one") && runs(&mut window, "two"));
}

/// Before it does anything again, also what waits for a time.
#[test]
fn trust_taken_back_in_one_window_counts_in_the_other() {
    let script = "@command(\"Mark\")\nfunc mark() { hex.title_note(\"marked\"); }\n\
                  func main() { hex.title_note(\"runs\"); hex.every(100ms, () => hex.title_note(\"later\")); }";
    let place = Place::new().with("one", "", script).with("two", "", MARK).with("three", "", MARK);
    let mut first = place.start();
    for id in ["one", "two", "three"] {
        trusted(&mut first, id);
    }
    let mut second = place.start();
    assert!(["one", "two", "three"].iter().all(|id| runs(&mut second, id)));

    app(&mut first).extensions.take_trust_back("one").unwrap();
    std::thread::sleep(Duration::from_millis(150));
    second.frame();
    assert!(!runs(&mut second, "one") && runs(&mut second, "two"));
    assert_eq!(trust_in(&mut second, "one"), Trust::Missing);
    let said = mistakes(&mut second);
    assert!(said.iter().any(|said| said.contains("revoked in another window")), "{said:?}");

    app(&mut first).extensions.take_trust_back("two").unwrap();
    command(&mut second, "two", "Mark");
    assert_ne!(note(&mut second, "two").as_deref(), Some("marked"));
    assert!(!runs(&mut second, "two") && runs(&mut second, "three"));
    // Nor does it start there again.
    assert!(app(&mut second).extensions.set_enabled("two", true).unwrap_err().is_about_trust());

    fs::write(place.record(), "broken").unwrap();
    command(&mut second, "three", "Mark");
    assert_ne!(note(&mut second, "three").as_deref(), Some("marked"));
    assert!(!runs(&mut second, "three"));
}

#[test]
fn nothing_can_move_between_files_without_another_checksum() {
    let sum = |files: &[(&str, &str)]| {
        let folder = tempfile::tempdir().unwrap();
        for (name, text) in files {
            fs::write(folder.path().join(name), text).unwrap();
        }
        OwnFiles::read(folder.path()).unwrap().sum().to_owned()
    };
    let all = [
        sum(&[("a", "bc"), ("d", "")]),
        sum(&[("a", "b"), ("d", "c")]),
        sum(&[("ab", "c"), ("d", "")]),
        sum(&[("a", "bcd")]),
        sum(&[("a", "bc")]),
        sum(&[]),
    ];
    for (at, one) in all.iter().enumerate() {
        assert_eq!(one.len(), 64);
        assert!(!all[at + 1..].contains(one), "{at}");
    }
    assert_eq!(sum(&[("a", "bc"), ("d", "")]), all[0], "the folder's own name isn't in it");
}
