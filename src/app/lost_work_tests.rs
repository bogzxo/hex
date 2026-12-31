//! Ways in which Hex once destroyed a file or dropped what somebody had typed.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use horizon::ui::platform::{InjectableDialogs, PlatformDialogs};
use horizon_input::Key;
use horizon_ui::commands::KeyStroke;

use super::shortcut_tests::{app, press, with_a_file};
use super::typing_tests::Window;
use crate::bridge::AppAction;
use crate::editor::{DiffKind, TextEncoding, encode_text};
use crate::workspace::ExplorerPanel;

const SAVE: KeyStroke = KeyStroke::new(Key::S, true, false, false);

/// Hex with a project in a folder that is gone at the end.
struct Open {
    window: Window,
    folder: PathBuf,
}

impl Open {
    fn new(name: &str) -> Self {
        let (window, folder) = with_a_file(name);
        Self { window, folder }
    }

    fn file(&self, name: &str) -> PathBuf {
        self.folder.join("project").join(name)
    }

    fn write(&self, name: &str, bytes: impl AsRef<[u8]>) -> PathBuf {
        let file = self.file(name);
        fs::write(&file, bytes).expect("a file");
        file
    }

    fn do_it(&mut self, action: AppAction) {
        app(&mut self.window).dispatch(action);
        self.window.frame();
        self.window.frame();
    }

    fn command(&mut self, id: &str) {
        self.do_it(AppAction::RunCommand(id.to_owned()));
    }

    /// What a click on the file in Source Control opens.
    fn compare(&mut self, file: &Path, before: &str) {
        let after = fs::read_to_string(file).unwrap_or_default();
        app(&mut self.window).with_editor(|editor| {
            editor.open_diff(file, DiffKind::Changes, "a comparison", before, &after, None);
        });
        app(&mut self.window).mount_active_editor();
        self.window.frame();
        self.window.frame();
    }

    fn type_into_the_comparison(&mut self, text: &str) -> String {
        let typed = app(&mut self.window).documents_with_shown_diff(|diff| {
            diff.right_editor_mut().insert_text(text);
            diff.right_editor().document().text()
        });
        typed.expect("the comparison is shown")
    }

    fn compared(&mut self) -> String {
        app(&mut self.window).documents_with_shown_diff(|diff| diff.right_editor().document().text()).expect("the comparison is shown")
    }

    /// The names of the tabs, and which of them have unsaved changes.
    fn tabs(&mut self) -> Vec<(String, bool)> {
        let app = app(&mut self.window);
        let tabs = app.with_editor(|editor| editor.tabs().iter().map(|tab| (tab.name().to_owned(), tab.is_dirty())).collect());
        app.mount_active_editor();
        tabs
    }

    /// The text of the tab in front, after `put` is in place of `out` if they are given.
    fn text(&mut self, change: Option<(&str, &str)>) -> String {
        let app = app(&mut self.window);
        let text = app.with_editor(|editor| {
            let tab = editor.active_tab_mut().expect("a tab");
            if let Some((out, put)) = change {
                let text = tab.document().text();
                assert!(text.contains(out), "{out} is not in {text}");
                tab.document_mut().replace(&text.replace(out, put));
            }
            tab.document().text()
        });
        app.mount_active_editor();
        text
    }

    /// The Explorer knows the files that are there now.
    fn look_at_the_folder(&mut self) {
        let app = app(&mut self.window);
        let panel = app.explorer_panel.expect("the Explorer");
        let looked = app.with_sidebar_ui(|ui| ui.get_mut::<ExplorerPanel>(panel).map(|panel| drop(panel.check_changes_now())));
        assert_eq!(looked.flatten(), Some(()));
    }

    fn until(&mut self, what: &str, is: impl Fn(&mut Self) -> bool) {
        let end = Instant::now() + Duration::from_secs(20);
        while !is(self) {
            assert!(Instant::now() < end, "{what}: {}", app(&mut self.window).shell_said());
            self.window.frame();
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

impl Drop for Open {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.folder);
    }
}

#[test]
fn a_comparison_of_something_that_is_no_text_is_never_written() {
    let mut open = Open::new("lost-picture");
    let bytes = b"\x89PNG\r\n\x1a\n\x00\xff\xfe picture".to_vec();
    for (name, bytes) in [("hero.png", bytes), ("noise.txt", b"Gr\xfc\x01\xdfe\r\n".to_vec())] {
        let file = open.write(name, &bytes);
        open.compare(&file, "before\n");
        press(&mut open.window, SAVE);
        open.do_it(AppAction::SaveAll);
        // Not after a key either.
        open.type_into_the_comparison("x");
        press(&mut open.window, SAVE);
        assert_eq!(fs::read(&file).expect("the file"), bytes, "{name}");
    }
    let gone = open.file("gone.rs");
    open.compare(&gone, "before\n");
    press(&mut open.window, SAVE);
    assert!(!gone.exists(), "a deleted file comes back empty");
}

#[test]
fn a_comparison_keeps_the_encoding_and_the_ends_of_lines() {
    let mut open = Open::new("lost-lines");
    let western = TextEncoding::Legacy(encoding_rs::WINDOWS_1252);
    let bytes = |text: &str, encoding| encode_text(text, encoding).expect("it has all of them");
    let texts = [
        (TextEncoding::Utf8, "one\r\ntwo\r\n"),
        (TextEncoding::Utf16Le, "eins\r\nzwei\r\n"),
        (TextEncoding::Utf8Bom, "a\r\nb\nc\r\n"),
        (western, "// Gr\u{f6}\u{df}e f\u{fc}r \u{c4}nderungen\r\n"),
    ];
    for (n, (encoding, text)) in texts.into_iter().enumerate() {
        // Each has a comparison of its own. One that is open already takes the new text and leaves the caret where it is.
        let file = open.write(&format!("lines-{n}.txt"), bytes(text, encoding));
        open.compare(&file, "before\n");
        open.type_into_the_comparison("new ");
        press(&mut open.window, SAVE);
        assert_eq!(fs::read(&file).expect("the file"), bytes(&format!("new {text}"), encoding), "{encoding:?}");
        assert!(open.tabs().iter().all(|tab| !tab.1));
    }
}

#[test]
fn a_comparison_asks_before_it_writes_over_another_change() {
    let mut open = Open::new("lost-other");
    let file = open.write("both.rs", "one\n");
    open.compare(&file, "before\n");
    let mine = open.type_into_the_comparison("mine ");
    fs::write(&file, "of another program\n").expect("written");
    press(&mut open.window, SAVE);
    open.until("a question", |open| app(&mut open.window).asked().is_some());
    assert_eq!(fs::read_to_string(&file).expect("the file"), "of another program\n");
    app(&mut open.window).answer("Reload from Disk");
    open.until("answered", |open| app(&mut open.window).asked().is_none());
    assert_eq!((open.compared().as_str(), open.tabs().last().expect("a tab").1), ("of another program\n", false));
    // As the question says, a step back brings mine.
    app(&mut open.window).documents_with_shown_diff(|diff| diff.right_editor_mut().document_mut().undo());
    assert_eq!(open.compared(), mine);
    press(&mut open.window, SAVE);
    assert_eq!(fs::read_to_string(&file).expect("the file"), mine);
}

#[test]
fn a_comparison_that_is_opened_again_keeps_what_was_typed() {
    let mut open = Open::new("lost-again");
    let file = open.write("again.rs", "one\n");
    open.compare(&file, "before\n");
    let typed = open.type_into_the_comparison("typed ");
    open.compare(&file, "before\n");
    assert_eq!(open.compared(), typed);
    app(&mut open.window).with_editor(|editor| editor.close_diffs_for_path(&file));
    assert_eq!(open.tabs().last(), Some(&("a comparison".to_owned(), true)));
    press(&mut open.window, SAVE);
    // Without unsaved text it shows the file as it is now.
    fs::write(&file, "two\n").expect("written");
    open.compare(&file, "before\n");
    assert_eq!(open.compared(), "two\n");
}

/// Another program deletes a file with unsaved text here, or the folder it lies in, or everything in the project.
#[test]
fn unsaved_text_stays_when_its_file_is_deleted() {
    for gone in ["inner/kept.rs", "inner", ""] {
        let mut open = Open::new("lost-file");
        fs::create_dir(open.file("inner")).expect("a folder");
        let file = open.write("inner/kept.rs", "one\n");
        open.do_it(AppAction::OpenFile(file.clone()));
        open.text(Some(("one", "nobody saved this")));
        open.compare(&file, "before\n");
        open.type_into_the_comparison("nor this ");
        open.look_at_the_folder();
        let gone = open.file(gone);
        // The folder of the project itself may stay, since Hex watches it.
        let _ = if gone == file { fs::remove_file(&gone) } else { fs::remove_dir_all(&gone) };
        assert!(!file.exists());
        let kept = |open: &mut Open| {
            let tabs = open.tabs();
            tabs.iter().filter(|tab| tab.1).map(|tab| tab.0.clone()).collect::<Vec<_>>()
        };
        open.until("noticed", |open| app(&mut open.window).with_editor(|editor| editor.deleted_tabs().count()) > 0);
        open.look_at_the_folder();
        for _ in 0..60 {
            open.window.frame();
        }
        assert_eq!(kept(&mut open), ["kept.rs", "a comparison"]);
        assert!(open.compared().starts_with("nor this "), "{}", open.compared());
        open.do_it(AppAction::OpenFile(file.clone()));
        assert_eq!(open.text(None), "nobody saved this\n");
        assert!(super::tab_tests::names(&mut open.window).contains(&"kept.rs (deleted) *".to_owned()));
        // Saving brings the file back, and its folder with it.
        press(&mut open.window, SAVE);
        open.until("saved", |_| file.exists());
        assert_eq!(fs::read_to_string(&file).expect("the file"), "nobody saved this\n");
    }
}

#[test]
fn a_file_that_goes_takes_no_other_tab_with_it() {
    for comparison_first in [false, true] {
        let mut open = Open::new("lost-neighbour");
        let file = open.file("main.rs");
        open.compare(&file, "before\n");
        if comparison_first {
            open.do_it(AppAction::MoveTab(1, 0));
        }
        open.do_it(AppAction::NewFile);
        open.text(Some(("", "nobody saved this")));
        let tabs = open.tabs();
        assert!(tabs.len() == 3 && tabs[usize::from(comparison_first)].0 == "main.rs", "{tabs:?}");
        open.look_at_the_folder();
        fs::remove_file(&file).expect("removed");
        // The comparison goes. The file's own tab stays, since its text is the only one left.
        open.until("noticed", |open| open.tabs().len() < 3);
        for _ in 0..30 {
            open.window.frame();
        }
        let tabs = open.tabs();
        assert_eq!(tabs, [("main.rs".to_owned(), false), ("Untitled".to_owned(), true)]);
    }
}

#[test]
fn a_comparison_of_a_file_that_is_no_text_any_more_is_not_written() {
    let mut open = Open::new("lost-later-bytes");
    let file = open.write("later.txt", "one\n");
    open.compare(&file, "before\n");
    open.type_into_the_comparison("mine ");
    let bytes = b"one\0two\n";
    fs::write(&file, bytes).expect("another program");
    press(&mut open.window, SAVE);
    open.until("a question", |open| app(&mut open.window).asked().is_some());
    app(&mut open.window).answer("Reload from Disk");
    open.until("answered", |open| app(&mut open.window).asked().is_none());
    open.type_into_the_comparison("x");
    press(&mut open.window, SAVE);
    assert_eq!(fs::read(&file).expect("the file"), bytes);
}

const NOTEBOOK: &str = "{\r\n \"cells\": [\r\n  {\r\n   \"cell_type\": \"code\",\r\n   \"execution_count\": null,\r\n   \"id\": \"a\",\r\n   \"metadata\": {},\r\n   \
    \"outputs\": [],\r\n   \"source\": [\"first = 1\"]\r\n  }\r\n ],\r\n \"metadata\": {},\r\n \"nbformat\": 4,\r\n \"nbformat_minor\": 5\r\n}\r\n";

#[test]
fn a_notebook_that_is_opened_again_or_left_keeps_its_changes() {
    let mut open = Open::new("lost-notebook");
    let (one, two) = (open.write("one.ipynb", NOTEBOOK), open.write("two.ipynb", NOTEBOOK));
    open.do_it(AppAction::OpenFile(one.clone()));
    assert!(open.tabs().iter().all(|tab| !tab.1), "nothing was typed yet");
    open.text(Some(("first = 1", "first = 2")));
    open.do_it(AppAction::OpenFile(one.clone()));
    assert!(open.text(None).contains("first = 2"));
    assert_eq!(app(&mut open.window).asked(), None);

    open.do_it(AppAction::OpenFile(two.clone()));
    app(&mut open.window).answer("Cancel");
    assert!(open.text(None).contains("first = 2"));
    open.command("notebook.new");
    app(&mut open.window).answer("Cancel");
    assert!(open.text(None).contains("first = 2"));
    assert_eq!(fs::read_to_string(&one).expect("the notebook"), NOTEBOOK);

    open.do_it(AppAction::OpenFile(two));
    app(&mut open.window).answer("Save");
    assert!(open.text(None).contains("first = 1"));
    let saved = fs::read_to_string(&one).expect("the notebook");
    assert!(saved.contains("first = 2") && saved.matches('\n').count() == saved.matches("\r\n").count(), "{saved}");
}

#[test]
fn commands_for_a_notebook_are_in_the_palette_beside_one() {
    let mut open = Open::new("palette-notebook");
    let offered = |open: &mut Open, id: &str| {
        let app = app(&mut open.window);
        app.shell_refresh_palette_sources();
        let runs = |action: &AppAction| matches!(action, AppAction::RunCommand(run) if run == id);
        app.shell_state.palette.all_commands().iter().any(|command| runs(&command.action))
    };
    assert!(!offered(&mut open, "notebook.run_all") && !offered(&mut open, "table.toggle"));
    assert!(offered(&mut open, "notebook.new"));
    let notebook = open.write("one.ipynb", NOTEBOOK);
    open.do_it(AppAction::OpenFile(notebook));
    open.until("no notebook", |open| offered(open, "notebook.run_all"));
    let table = open.write("points.csv", "name,points\nAda,3\n");
    open.do_it(AppAction::OpenFile(table));
    open.until("no table", |open| offered(open, "table.toggle"));
    assert!(!offered(&mut open, "notebook.run_all"));
}

#[test]
fn a_notebook_is_saved_as_one_and_not_over_another_change() {
    let dialogs = Arc::new(InjectableDialogs::default());
    let _scope = PlatformDialogs::use_on_this_thread(dialogs.clone());
    let mut open = Open::new("lost-notebook-as");
    let one = open.write("one.ipynb", NOTEBOOK);
    open.do_it(AppAction::OpenFile(one.clone()));
    open.text(Some(("first = 1", "first = 2")));
    let other = NOTEBOOK.replace("first = 1", "first = 7");
    fs::write(&one, &other).expect("another program");
    press(&mut open.window, SAVE);
    app(&mut open.window).answer("Cancel");
    assert_eq!(fs::read_to_string(&one).expect("the notebook"), other);

    dialogs.push_save_file(Some(open.file("mine").to_string_lossy().into_owned()));
    open.do_it(AppAction::SaveActiveAs);
    let mine = open.file("mine.ipynb");
    let json: serde_json::Value = serde_json::from_slice(&fs::read(&mine).expect("a notebook")).expect("JSON");
    assert_eq!(json["cells"].as_array().map(Vec::len), Some(1));
    assert!(open.tabs().contains(&("mine.ipynb".to_owned(), false)), "{:?}", open.tabs());

    // The question at closing saves the notebook too.
    open.text(Some(("first = 2", "first = 3")));
    open.do_it(AppAction::CloseActiveTab);
    app(&mut open.window).answer("Save");
    assert!(fs::read_to_string(&mine).expect("the notebook").contains("first = 3"));
    assert!(!open.tabs().iter().any(|tab| tab.0 == "mine.ipynb"), "{:?}", open.tabs());
}

#[test]
fn the_page_of_a_project_changes_only_the_field_that_was_changed() {
    let mut open = Open::new("lost-project");
    let text = "// Mine.\nproject {\n    name: \"Yard\",\n    namespace: Yard,\n    version: 0.1.0,\n    typing: checked, // for now\n    \
        lints: { unused: deny },\n    save_folder: \"yard\",\n}\n\nfunc build() {}\n";
    let file = open.write("project.hor", text);
    open.command("hidl.project_settings");
    let enter = |open: &mut Open, typing: &str| {
        let value = horizon_hidl::Value::String(typing.to_owned());
        app(&mut open.window).settings_window().expect("the settings").page_mut().enter("project.typing", value);
        open.window.frame();
        open.window.frame();
    };
    // Somebody adds a field while the page is open.
    let since = text.replace("    save_folder", "    tags: [player],\n    save_folder");
    fs::write(&file, &since).expect("written");
    {
        let app = app(&mut open.window);
        let page = app.settings_window().expect("the settings").page_mut();
        assert!(page.enter("project.typing", horizon_hidl::Value::String("strict".into())));
        assert!(page.enter("project.version", horizon_hidl::Value::String("0.2.0".into())));
        // The file check was due before the panel handed over either setting.
        app.project_page_look_is_due();
        app.project_page_tick();
    }
    open.window.frame();
    open.window.frame();
    let wanted = since.replace("typing: checked", "typing: strict").replace("version: 0.1.0", "version: 0.2.0");
    assert_eq!(fs::read_to_string(&file).expect("the project"), wanted);
    fs::write(&file, "project {").expect("written");
    enter(&mut open, "loose");
    assert_eq!(fs::read_to_string(&file).expect("the project"), "project {");
}

#[test]
fn excerpts_are_asked_about_and_never_put_over_newer_text() {
    let mut open = Open::new("lost-excerpts");
    let (shut, shown) = (open.write("shut.txt", "alpha\r\nbeta\ngamma\r\n"), open.write("shown.txt", "alpha\nbeta\n"));
    open.do_it(AppAction::OpenFile(shown.clone()));
    let matches = [(shut.clone(), 0), (shown.clone(), 0)];
    app(&mut open.window).multibuffer_open_search("alpha", &matches);
    open.text(Some(("alpha", "omega")));

    // Another search asks first.
    app(&mut open.window).multibuffer_open_search("beta", &matches);
    app(&mut open.window).answer("Cancel");
    assert!(open.text(None).contains("omega"));

    // Something is typed into the file itself since.
    app(&mut open.window).with_editor(|editor| {
        let index = editor.index_of_path(&shown).expect("its tab");
        editor.tab_mut(index).expect("its tab").document_mut().replace("alpha\nbeta\nand more\n");
    });
    assert!(app(&mut open.window).multibuffer_save_all().is_none());
    let text = |open: &mut Open| {
        app(&mut open.window).with_editor(|editor| editor.tab(editor.index_of_path(&shown).expect("its tab")).expect("its tab").document().text())
    };
    assert_eq!(text(&mut open), "alpha\nbeta\nand more\n");
    assert_eq!(fs::read_to_string(&shut).expect("the file"), "omega\r\nbeta\ngamma\r\n", "each line keeps its end");

    // With the old text back it can be saved, and closing saves the file behind the tab as well.
    app(&mut open.window).with_editor(|editor| {
        let index = editor.index_of_path(&shown).expect("its tab");
        editor.tab_mut(index).expect("its tab").document_mut().replace("alpha\nbeta\n");
    });
    open.do_it(AppAction::CloseActiveTab);
    app(&mut open.window).answer("Save");
    assert_eq!(fs::read_to_string(&shown).expect("the file"), "omega\nbeta\n");
    assert!(open.tabs().iter().all(|tab| !tab.1 && !tab.0.starts_with("Excerpts")), "{:?}", open.tabs());
}

#[test]
fn the_settings_open_as_text() {
    let mut open = Open::new("lost-settings");
    open.command("settings.open_file");
    let tabs = open.tabs();
    assert!(tabs.iter().any(|tab| tab.0 == "settings.hor"), "{tabs:?}: {}", app(&mut open.window).shell_said());
    open.command("keybindings.open_file");
    let tabs = open.tabs();
    assert!(tabs.iter().any(|tab| tab.0 == crate::settings::KEYS_FILE), "{tabs:?}: {}", app(&mut open.window).shell_said());
}

/// The button of the Settings window opened a second list of the shortcuts, and a key recorded in that one was never kept.
#[test]
fn the_settings_window_leads_to_the_shortcuts_that_are_kept() {
    use crate::settings::SettingsPanelTab;
    let mut open = Open::new("lost-shortcuts");
    open.do_it(AppAction::OpenSettings);
    let tab = |open: &mut Open| app(&mut open.window).settings_window().expect("the settings").tab();
    assert_eq!(tab(&mut open), SettingsPanelTab::Preferences);
    // The last button of the foot.
    let id = app(&mut open.window).subwindows_settings_widget().expect("the settings");
    let place = app(&mut open.window).ui.bounds(id).expect("it is there");
    let press = app(&mut open.window).settings_window().expect("the settings").page().foot_button(place, 1).expect("the button");
    open.window.click(press.center().x, press.center().y);
    assert_eq!(tab(&mut open), SettingsPanelTab::KeyboardShortcuts);
}

#[test]
fn configuring_the_tasks_writes_a_file_once_and_opens_it_after_that() {
    let mut open = Open::new("lost-tasks");
    let root = app(&mut open.window).primary_root().expect("a folder is open");
    fs::write(root.join("go.mod"), "module lamp\n").expect("a project");
    open.command("tasks.configure_tasks");
    let file = root.join(".hex/tasks.hor");
    let text = fs::read_to_string(&file).expect("the file with the tasks");
    assert!(text.contains("command: \"go build ./...\""), "the folder says what it is: {text}");
    assert!(open.tabs().iter().any(|tab| tab.0 == "tasks.hor"), "{:?}", open.tabs());

    let mine = text.replace("go test ./...", "go test -race ./...");
    fs::write(&file, &mine).expect("written");
    open.command("tasks.configure_tasks");
    assert!(!app(&mut open.window).dawn_picker_open(), "nothing is asked");
    assert_eq!(fs::read_to_string(&file).expect("the file"), mine);
}

/// The text of a shown tab is in the window, and not in the tab.
#[test]
fn changes_in_the_tab_that_is_shown_are_known_everywhere() {
    let mut open = Open::new("lost-shown");
    let file = open.file("main.rs");
    open.text(Some(("one(1)", "only_in_the_window(1)")));
    let hex = app(&mut open.window);
    assert!(hex.mounted_tab.is_some(), "it is shown");
    assert!(hex.documents_is_unsaved(hex.editor.active_tab().expect("a tab")));
    // The Explorer keeps its hands off a file that has unsaved changes.
    hex.workspace_on_window_focus();
    let explorer = hex.explorer_panel.expect("the Explorer");
    let known = hex.with_sidebar_ui(|ui| {
        ui.get_mut::<ExplorerPanel>(explorer).map(|panel| panel.workspace().is_file_unsaved(&file))
    });
    assert_eq!(known.flatten(), Some(true));

    // Undone, it is as its file again.
    open.text(Some(("only_in_the_window(1)", "one(1)")));
    let hex = app(&mut open.window);
    assert!(!hex.documents_is_unsaved(hex.editor.active_tab().expect("a tab")));

    // The right side of a comparison is typed into as well.
    let text = fs::read_to_string(&file).expect("the file");
    open.compare(&file, "before\n");
    let hex = app(&mut open.window);
    assert!(!hex.documents_is_unsaved(hex.editor.active_tab().expect("a tab")));
    open.type_into_the_comparison("typed\n");
    let hex = app(&mut open.window);
    assert!(hex.documents_is_unsaved(hex.editor.active_tab().expect("a tab")));
    assert_eq!(fs::read_to_string(&file).expect("the file"), text);
}

#[test]
fn a_search_that_runs_again_finds_what_is_typed_in_the_tab_that_is_shown() {
    let mut open = Open::new("lost-search");
    open.do_it(AppAction::OpenFindInFiles);
    open.text(Some(("one(1)", "only_in_the_window(1)")));
    let search = app(&mut open.window).search_panel.expect("the search");
    app(&mut open.window).with_sidebar_ui(|ui| {
        let panel = ui.get_mut::<crate::search::SearchPanel>(search).expect("the search");
        panel.state_mut().set_query("only_in_the_window");
    });
    app(&mut open.window).workspace_refresh_active_search();
    assert!(app(&mut open.window).mounted_tab.is_some(), "the text is back in the window");
    open.until("the text in the window is found", |open| {
        let found = app(&mut open.window).with_sidebar_ui(|ui| {
            ui.get_mut::<crate::search::SearchPanel>(search).map(|panel| panel.state().results().len())
        });
        found.flatten() == Some(1)
    });
}
