//! Hex's own files that people write by hand too, `settings.hor`, the keys and a project's `.hex/settings.hor`: what Hex says about a
//! mistake in one of them, and what it does when one was saved in the editor.

use std::io;
use std::path::{Path, PathBuf};

use super::shell::{NoticeAction, NoticeSeverity};
use super::HexApp;
use crate::bridge::AppAction;
use crate::modules::ModuleId;
use crate::settings::{FileMistake, KEYS_FILE_BEFORE, Keybindings, SessionPaths, keys_by_id, save_to};
use horizon_ui::settings::SettingsStorage;

/// Which of the files it is.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Of {
    User,
    Project,
    Keys,
}

/// Before release 14 the keys file named a command by its menu label, and a better label would have taken the shortcut off its command.
/// This puts the ids there at the first start and keeps the file of before beside it. It is the only place that reads labels.
/// `Ok(true)` when it was done now.
pub(super) fn name_keys_by_id(storage: &dyn SettingsStorage, paths: &SessionPaths) -> io::Result<bool> {
    let before = paths.keys_file.with_file_name(KEYS_FILE_BEFORE);
    if storage.exists(&before) {
        return Ok(false);
    }
    let has_file = storage.exists(&paths.keys_file);
    let old = if has_file { Some(&paths.keys_file) } else { paths.legacy_keys_file.as_ref().filter(|file| storage.exists(file)) };
    let Some(old) = old else { return Ok(false) };
    let text = storage.read(old)?;
    // Also those of a part that is off now, and by the names that changed in this release.
    let commands = super::all_commands(&crate::tools::Tools::default(), |_: ModuleId| true);
    let id_of = |label: &str| {
        let now = commands.iter().find(|command| command.label.trim_end_matches('.') == label).map(|command| command.id);
        now.or_else(|| crate::palette::OLD_NAMES.iter().find(|(_, name)| *name == label).map(|(id, _)| *id))
    };
    let Some(new) = keys_by_id(&text, id_of) else { return Ok(false) };
    if has_file {
        storage.write(&before, &text)?;
    }
    let written = storage.write(&paths.keys_file, &new);
    if written.is_err() && has_file {
        // The next start tries it again.
        let _ = std::fs::remove_file(&before);
    }
    written.map(|()| true)
}

impl HexApp {
    fn settings_files(&self) -> Vec<(Of, PathBuf)> {
        let settings = self.settings.borrow();
        let keys = self.session_state.controller.paths().map(|paths| paths.keys_file.clone());
        let user = settings.file_path().map(|file| (Of::User, file.to_path_buf()));
        let project = settings.workspace_path().map(|file| (Of::Project, file.to_path_buf()));
        user.into_iter().chain(project).chain(keys.map(|file| (Of::Keys, file))).collect()
    }

    /// Says where the mistake is, with a button that goes there.
    pub(super) fn settings_files_say(&mut self, mistake: &FileMistake) {
        let rest = match mistake.line {
            0 => "Hex doesn't write into it until that is repaired.",
            _ => "Hex uses what it can read of it, and doesn't write into it until that is repaired.",
        };
        self.settings_files_notice(mistake, format!("{mistake}. {rest}"));
    }

    /// A change in the Settings window couldn't be saved. If a mistake in one of the files is the reason, it says so.
    pub(super) fn settings_files_save_failed(&mut self, message: &str) {
        let mistakes: Vec<FileMistake> = match self.session_state.storage.clone() {
            Some(storage) => {
                let look = |(of, file): (Of, PathBuf)| match of {
                    Of::Keys => Keybindings::mistake_in(storage.as_ref(), &file),
                    _ => FileMistake::in_settings(storage.as_ref(), &file),
                };
                self.settings_files().into_iter().filter_map(look).collect()
            }
            None => Vec::new(),
        };
        if mistakes.is_empty() {
            self.set_status(format!("Could not save settings: {message}"), true);
        }
        for mistake in mistakes {
            let text = format!("Your change counts now, but it is only saved once {} is repaired. {mistake}.", mistake.name());
            self.settings_files_notice(&mistake, text);
        }
    }

    fn settings_files_notice(&mut self, mistake: &FileMistake, text: String) {
        // One card for one file.
        self.settings_files_take_back(&mistake.file);
        let open = AppAction::OpenFileAt {
            path: mistake.file.clone(),
            line: mistake.line.saturating_sub(1),
            column: mistake.column.saturating_sub(1),
        };
        let open = NoticeAction::new(format!("Open {}", mistake.name()), open);
        // It stays, as nothing is saved until somebody repairs the file.
        self.shell_ask(NoticeSeverity::Warning, text.clone(), vec![open], None);
        self.session_state.mistakes_said.push((mistake.file.clone(), text));
    }

    fn settings_files_take_back(&mut self, file: &Path) {
        let (gone, kept) = std::mem::take(&mut self.session_state.mistakes_said).into_iter().partition(|(of, _)| of == file);
        self.session_state.mistakes_said = kept;
        let gone: Vec<(PathBuf, String)> = gone;
        if !gone.is_empty() {
            self.shell_take_back(&gone.into_iter().map(|(_, text)| text).collect::<Vec<_>>());
        }
    }

    /// Writes down now which folders are trusted. Hex may be ended from outside at any time, and then nobody should be asked again, and
    /// above all no folder should be trusted again from which the trust was taken.
    pub(super) fn settings_files_keep_trust(&mut self) {
        if self.settings.borrow().trusted_folders == self.tools.policy.trusted_folders {
            return;
        }
        self.settings.borrow_mut().trusted_folders = self.tools.policy.trusted_folders.clone();
        let Some(storage) = self.session_state.storage.clone() else { return };
        let Some((_, file)) = self.settings_files().into_iter().find(|(of, _)| *of == Of::User) else { return };
        let failed = save_to(storage.as_ref(), &file, &self.settings.borrow()).err();
        if let Some(error) = failed {
            self.set_status(error.to_string(), true);
        }
    }

    /// `path` was saved in the editor. If it is one of the files, Hex takes in what is in it now, and what was changed in the Settings
    /// window while there was a mistake in the file goes into it. A save that nobody `asked` for says nothing about a mistake, since
    /// whoever typed isn't through yet.
    pub(super) fn settings_files_saved(&mut self, path: &Path, asked: bool) {
        let Some(storage) = self.session_state.storage.clone() else { return };
        let Some((of, file)) = self.settings_files().into_iter().find(|(_, file)| same_path(file, path)) else { return };
        let mistake = match of {
            Of::User => self.settings.borrow_mut().take_in_file(storage.as_ref(), &file),
            Of::Keys => self.keybindings.borrow_mut().take_in_file(storage.as_ref(), &file),
            Of::Project => {
                let folder = file.parent().and_then(Path::parent);
                self.settings.borrow_mut().load_workspace(folder, storage.as_ref())
            }
        };
        if let Some(mistake) = mistake {
            if asked {
                self.settings_files_say(&mistake);
            }
            // AI may be off now, which holds also in a file with a mistake.
            self.preferences_refresh_panel();
            return;
        }
        self.settings_files_take_back(&file);
        // Writes only if something was changed in Hex that the file doesn't have.
        let failed = match of {
            Of::User => save_to(storage.as_ref(), &file, &self.settings.borrow()).err().map(|error| error.to_string()),
            Of::Keys => self.keybindings.borrow().save_to(storage.as_ref(), &file).err().map(|error| error.to_string()),
            Of::Project => self.settings.borrow_mut().save_workspace(storage.as_ref()),
        };
        if let Some(error) = failed {
            self.set_status(error, true);
        }
        if of == Of::Keys {
            self.preferences_on_keybindings_changed();
        }
        self.preferences_refresh_panel();
        self.preferences_refresh();
    }
}

fn same_path(a: &Path, b: &Path) -> bool {
    a == b || std::fs::canonicalize(a).is_ok_and(|a| std::fs::canonicalize(b).is_ok_and(|b| a == b))
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;
    use std::rc::Rc;

    use horizon::GameEngine;
    use horizon_hidl::Value;
    use horizon_text::TextPosition;
    use horizon_ui::settings::{DiskStorage, SettingsStorage};

    use crate::HexApp;
    use crate::app::args::LaunchOptions;
    use crate::app::shortcut_tests::app;
    use crate::app::typing_tests::Window;
    use crate::bridge::AppAction;
    use crate::settings::{KEYS_FILE_BEFORE, SettingsPanelTab};

    const SETTINGS: &str = "\
// Mine.
let settings = {
    editor: {
        tab_size: 2,
        indent_guides: false,
        tab_size: 7,
    },
    extensions: {
        theirs: { colour: \"red\" },
    },
};
";
    const KEYS: &str = "\
let keys = {
    \"file.save_all\": \"Ctrl+Alt+F10\",
    \"file.save\": \"Ctrl+Alt+F11\",
    \"file.save_all\": \"Ctrl+Alt+F12\",
};
";
    const OF_THE_PROJECT: &str = "let settings = {\n    editor: {\n        insert_spaces: false,\n        rulers: vec4(1),\n    },\n};\n";

    fn folder(name: &str) -> std::path::PathBuf {
        let folder = std::env::temp_dir().join(format!("hex-mistakes-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(folder.join("data")).expect("a folder for the settings");
        fs::create_dir_all(folder.join("project").join(".hex")).expect("a project");
        folder
    }

    fn start(folder: &Path) -> Window {
        let mut app = HexApp::new(LaunchOptions::default());
        app.test_data_dir = Some(folder.join("data"));
        let mut window = Window(GameEngine::new(Default::default()));
        window.0.set_scene(app);
        window.frame();
        window.frame();
        window
    }

    /// Ctrl+S. The file is written beside the window, and a busy disk takes its time.
    fn save(window: &mut Window) {
        app(window).dispatch(AppAction::SaveActive);
        app(window).editor.finish_saves();
        window.frame();
        window.frame();
    }

    /// Enters `value` for a setting in the Settings window.
    fn enter(window: &mut Window, key: &str, value: Value) {
        app(window).subwindows_open_setting(key);
        window.frame();
        let hex = app(window);
        assert!(hex.settings_window().expect("the settings").page_mut().enter(key, value));
        window.frame();
        window.frame();
    }

    /// Takes line `line` (from 1) out of the file in the editor and saves it, like somebody who goes where the notice says.
    fn repair(window: &mut Window, file: &Path, line: usize) {
        app(window).dispatch(AppAction::OpenFileAt { path: file.to_owned(), line: line - 1, column: 0 });
        window.frame();
        app(window).with_mounted_editor(|code| {
            code.document_mut().move_to(TextPosition::new(line - 1, 0), false);
            code.document_mut().move_to(TextPosition::new(line, 0), true);
            code.insert_text("");
        });
        save(window);
    }

    fn key_of(window: &mut Window, command: &str) -> Option<String> {
        app(window).keybindings.borrow().shortcut_of(command).map(str::to_owned)
    }

    /// A key that stands twice is easily written by hand, and it cost all the settings and all the keys.
    #[test]
    fn a_key_that_stands_twice_costs_nothing_and_a_change_waits_for_the_repair() {
        let folder = folder("twice");
        let (settings, keys) = (folder.join("data").join("settings.hor"), folder.join("data").join("dawn_keys.hor"));
        fs::write(&settings, SETTINGS).expect("written");
        fs::write(&keys, KEYS).expect("written");
        let mut window = start(&folder);

        // Everything counts, of what stands twice the later one.
        {
            let hex = app(&mut window);
            let now = hex.settings.borrow();
            assert_eq!((now.tab_size, now.indent_guides), (7, false));
            assert!(now.extension_settings.contains_key("theirs"));
        }
        assert_eq!(key_of(&mut window, "file.save").as_deref(), Some("Ctrl+Alt+F11"));
        assert_eq!(key_of(&mut window, "file.save_all").as_deref(), Some("Ctrl+Alt+F12"));
        let said = app(&mut window).shell_said();
        assert!(said.contains("settings.hor has an error in line 6: "), "{said}");
        assert!(said.contains("dawn_keys.hor has an error in line 4: "), "{said}");

        // Changes in the Settings window count at once, and neither file is written.
        enter(&mut window, "wrap_code", Value::Bool(true));
        let all = "file.save_all";
        assert!(app(&mut window).keybindings.borrow_mut().rebind("edit.find_in_files", "Ctrl+Alt+F9", true));
        {
            let hex = app(&mut window);
            let panel = hex.settings_window().expect("the settings");
            panel.set_tab(SettingsPanelTab::KeyboardShortcuts);
            assert!(panel.save().is_err());
        }
        window.frame();
        assert!(app(&mut window).settings.borrow().wrap_code);
        assert_eq!(fs::read_to_string(&settings).expect("the settings"), SETTINGS);
        assert_eq!(fs::read_to_string(&keys).expect("the keys"), KEYS);
        let said = app(&mut window).shell_said();
        assert!(said.contains("it is only saved once settings.hor is repaired"), "{said}");
        assert!(said.contains("it is only saved once dawn_keys.hor is repaired"), "{said}");
        // Each file has one card.
        let cards = app(&mut window).shell_cards();
        assert_eq!(cards.iter().filter(|card| card.contains("has an error")).count(), 2, "{cards:?}");

        // Repaired in the editor, the files get what was changed meanwhile, and lose nothing that was in them.
        repair(&mut window, &settings, 6);
        repair(&mut window, &keys, 4);
        let text = fs::read_to_string(&settings).expect("the settings");
        for part in ["tab_size: 2", "indent_guides: false", "wrap_code: true", "colour: \"red\""] {
            assert!(text.contains(part), "{part} isn't in\n{text}");
        }
        let text = fs::read_to_string(&keys).expect("the keys");
        for part in ["Ctrl+Alt+F10", "Ctrl+Alt+F11", "Ctrl+Alt+F9"] {
            assert!(text.contains(part), "{part} isn't in\n{text}");
        }
        // They count without a new start.
        assert_eq!(app(&mut window).settings.borrow().tab_size, 2);
        assert_eq!(key_of(&mut window, all).as_deref(), Some("Ctrl+Alt+F10"));
        let cards = app(&mut window).shell_cards();
        assert!(!cards.iter().any(|card| card.contains("has an error")), "{cards:?}");
        drop(window);

        let mut again = start(&folder);
        {
            let hex = app(&mut again);
            let now = hex.settings.borrow();
            assert_eq!((now.tab_size, now.indent_guides, now.wrap_code), (2, false, true));
            assert_eq!(now.load_error(), None);
        }
        assert_eq!(key_of(&mut again, "edit.find_in_files").as_deref(), Some("Ctrl+Alt+F9"));
        drop(again);
        let _ = fs::remove_dir_all(folder);
    }

    /// The disk, on which nothing can be written while another program holds the files.
    #[derive(Clone, Default)]
    struct Held(Rc<std::cell::Cell<bool>>);

    impl SettingsStorage for Held {
        fn read(&self, path: &Path) -> std::io::Result<String> {
            DiskStorage.read(path)
        }

        fn write(&self, path: &Path, text: &str) -> std::io::Result<()> {
            if self.0.get() {
                return Err(std::io::ErrorKind::PermissionDenied.into());
            }
            DiskStorage.write(path, text)
        }

        fn exists(&self, path: &Path) -> bool {
            DiskStorage.exists(path)
        }
    }

    #[test]
    fn settings_of_a_project_that_could_not_be_written_are_written_later() {
        let folder = folder("held");
        let (first, second) = (folder.join("first"), folder.join("second"));
        for project in [&first, &second] {
            fs::create_dir_all(project).expect("a folder");
        }
        let mut window = start(&folder);
        app(&mut window).open_folder(first.clone());
        window.frame();
        let held = Held::default();
        held.0.set(true);
        app(&mut window).session_state.storage = Some(Rc::new(held.clone()));
        let failed = app(&mut window).settings.borrow_mut().set_workspace("tab_size", Value::Number(3.0), &held);
        assert!(failed.is_some());
        for _ in 0..3 {
            window.frame();
        }
        let file = first.join(".hex").join("settings.hor");
        assert!(!file.exists());

        // Another folder was opened meanwhile. The change is still one of the first.
        app(&mut window).open_folder(second.clone());
        window.frame();
        held.0.set(false);
        let end = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while !file.exists() {
            assert!(std::time::Instant::now() < end, "it is never written");
            window.frame();
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert!(fs::read_to_string(&file).expect("the settings").contains("tab_size: 3"));
        assert!(!second.join(".hex").join("settings.hor").exists());
        assert_eq!(app(&mut window).settings.borrow().pending_workspace_write_count(), 0);
        drop(window);
        let _ = fs::remove_dir_all(folder);
    }

    /// The keys file of release 13 names the commands by their labels of then.
    #[test]
    fn shortcuts_of_before_count_and_their_file_is_changed_once() {
        const BEFORE: &str = "\
// Mine.
let keys = {
    \"File: Save All\": \"Ctrl+Alt+F10\",
    \"Edit: Add Caret Above\": \"Ctrl+Alt+F11\",
    \"Terminal: Toggle Full-Size Pane\": \"Ctrl+Alt+F9\",
    \"Of an extension\": \"Ctrl+Alt+F8\",
    \"File: Save\": 5,
};
";
        let folder = folder("labels");
        let (keys, before) = (folder.join("data").join("dawn_keys.hor"), folder.join("data").join(KEYS_FILE_BEFORE));
        fs::write(&keys, BEFORE).expect("written");
        let mut window = start(&folder);
        for (command, key) in [("file.save_all", "Ctrl+Alt+F10"), ("edit.add_caret_above", "Ctrl+Alt+F11"), ("terminal.toggle_zoom", "Ctrl+Alt+F9")] {
            assert_eq!(key_of(&mut window, command).as_deref(), Some(key), "{command}");
        }
        assert_eq!(fs::read_to_string(&before).expect("the file of before"), BEFORE);
        let after = BEFORE
            .replace("File: Save All", "file.save_all")
            .replace("Edit: Add Caret Above", "edit.add_caret_above")
            .replace("Terminal: Toggle Full-Size Pane", "terminal.toggle_zoom")
            .replace("File: Save", "file.save");
        assert_eq!(fs::read_to_string(&keys).expect("the keys"), after);
        // The mistake in it is told as ever.
        let said = app(&mut window).shell_said();
        assert!(said.contains("dawn_keys.hor has an error in line 7: "), "{said}");
        drop(window);

        // From then on a label is only a name that no command has.
        let by_hand = "let keys = {\n    \"File: Save All\": \"Ctrl+Alt+F7\",\n    \"file.save\": \"Ctrl+Alt+F6\",\n};\n";
        fs::write(&keys, by_hand).expect("written");
        let mut again = start(&folder);
        assert_eq!(key_of(&mut again, "file.save").as_deref(), Some("Ctrl+Alt+F6"));
        assert_ne!(key_of(&mut again, "file.save_all").as_deref(), Some("Ctrl+Alt+F7"));
        assert_eq!(fs::read_to_string(&keys).expect("the keys"), by_hand);
        assert_eq!(fs::read_to_string(&before).expect("the file of before"), BEFORE);
        drop(again);
        let _ = fs::remove_dir_all(folder);
    }

    /// A shortcut is kept under the id, so two commands with one id would share it, and two with one label couldn't be told apart.
    #[test]
    fn every_command_has_an_id_and_a_label_of_its_own() {
        let commands = crate::app::all_commands(&crate::tools::Tools::default(), |_| true);
        assert!(commands.len() > 400, "{}", commands.len());
        let twice = |of: fn(&crate::bridge::CommandDescriptor) -> &str| {
            let mut names: Vec<&str> = commands.iter().map(of).collect();
            names.sort_unstable();
            names.windows(2).filter(|pair| pair[0] == pair[1]).map(|pair| pair[0].to_owned()).collect::<Vec<_>>()
        };
        assert_eq!(twice(|command| command.id), Vec::<String>::new());
        assert_eq!(twice(|command| command.label.trim_end_matches('.')), Vec::<String>::new());
        for (id, name) in crate::palette::OLD_NAMES {
            assert!(commands.iter().any(|command| command.id == *id), "{id} is no command");
            assert!(!commands.iter().any(|command| command.label.trim_end_matches('.') == *name), "{name} is still a label");
        }
    }

    /// Somebody who never repairs the file finds it as it was when Hex has ended, and it still counts at the next start.
    #[test]
    fn a_file_with_a_mistake_is_as_it_was_after_hex_has_ended() {
        let folder = folder("ended");
        let settings = folder.join("data").join("settings.hor");
        // Hex can't know what stands behind a bracket that is missing.
        for (text, tab_size, line) in [(SETTINGS, 7, 6), ("let settings = {\n    editor: {\n        tab_size: 7,\n        rulers 80,\n", 7, 4)] {
            fs::write(&settings, text).expect("written");
            for _ in 0..2 {
                let mut window = start(&folder);
                assert_eq!(app(&mut window).settings.borrow().tab_size, tab_size, "{text}");
                let said = app(&mut window).shell_said();
                assert!(said.contains(&format!("settings.hor has an error in line {line}: ")), "{said}");
                app(&mut window).session_shutdown();
                assert_eq!(fs::read_to_string(&settings).expect("the settings"), text);
            }
        }
        let _ = fs::remove_dir_all(folder);
    }

    #[test]
    fn the_settings_of_a_project_count_in_spite_of_a_mistake() {
        let folder = folder("project");
        let file = folder.join("project").join(".hex").join("settings.hor");
        fs::write(&file, OF_THE_PROJECT).expect("written");
        let mut window = start(&folder);
        app(&mut window).open_folder(folder.join("project"));
        window.frame();
        assert!(!app(&mut window).settings.borrow().insert_spaces);
        let said = app(&mut window).shell_said();
        assert!(said.contains(".hex/settings.hor has an error in line 4: "), "{said}");

        // A change for the project waits, and what is repaired by hand stays.
        let storage = app(&mut window).session_state.storage.clone().expect("a disk");
        let failed = app(&mut window).settings.borrow_mut().set_workspace("tab_size", Value::Number(3.0), storage.as_ref());
        assert!(failed.is_some());
        assert_eq!(fs::read_to_string(&file).expect("the settings"), OF_THE_PROJECT);
        app(&mut window).dispatch(AppAction::OpenFileAt { path: file.clone(), line: 3, column: 0 });
        window.frame();
        app(&mut window).with_mounted_editor(|code| {
            code.document_mut().move_to(TextPosition::new(3, 0), false);
            code.document_mut().move_to(TextPosition::new(4, 0), true);
            code.insert_text("        trim_whitespace: false,\n");
        });
        save(&mut window);
        let text = fs::read_to_string(&file).expect("the settings");
        for part in ["insert_spaces: false", "trim_whitespace: false", "tab_size: 3"] {
            assert!(text.contains(part), "{part} isn't in\n{text}");
        }
        drop(window);
        let _ = fs::remove_dir_all(folder);
    }

    /// What is written in the settings by hand counts as soon as it is saved, and what somebody else has in the file stays.
    #[test]
    fn settings_that_are_saved_in_the_editor_count_at_once() {
        let folder = folder("saved");
        let settings = folder.join("data").join("settings.hor");
        let text = "let settings = {\n    editor: {\n        tab_size: 2,\n        wrap_code: true,\n        of_a_newer_hex: 1,\n    },\n};\n";
        fs::write(&settings, text).expect("written");
        // The first start puts into an older file what this Hex keeps besides, like the version of the look. After it nothing changes but
        // what somebody does. That no panel is open here is something Hex remembers by itself, so it isn't written into the settings.
        let mut window = start(&folder);
        app(&mut window).session_shutdown();
        drop(window);
        let text = fs::read_to_string(&settings).expect("the settings");
        let mut window = start(&folder);
        assert!(app(&mut window).settings.borrow().wrap_code);
        let line = text.lines().position(|line| line.trim() == "wrap_code: true,").expect("the setting") + 1;
        repair(&mut window, &settings, line);
        let without = text.replace("        wrap_code: true,\n", "");
        assert_eq!(fs::read_to_string(&settings).expect("the settings"), without);
        {
            let hex = app(&mut window);
            let now = hex.settings.borrow();
            assert_eq!((now.wrap_code, now.tab_size), (false, 2));
        }
        // The next change in the Settings window is in the file at once, and doesn't bring back what was taken out.
        enter(&mut window, "tab_size", Value::Number(5.0));
        let now = fs::read_to_string(&settings).expect("the settings");
        assert!(now.contains("tab_size: 5") && now.contains("of_a_newer_hex: 1") && !now.contains("wrap_code"), "{now}");
        drop(window);
        let _ = fs::remove_dir_all(folder);
    }
}
