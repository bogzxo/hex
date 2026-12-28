//! The settings and shortcuts written to a file, and one of another computer taken in after a look at what it changes.
use super::HexApp;
use super::ask::Question;
use crate::settings::{PROFILE_FILE, Profile, ProfileChanges, SettingsPanelTab};
use horizon::ui::file_browser::FileDialogRequest;
use horizon::ui::platform::PlatformDialogs;
use horizon_ui::settings::{DiskStorage, SettingsStorage};
use std::path::{Path, PathBuf};

fn name_of(path: &Path) -> String {
    path.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

/// Where the dialogs start, as such a file belongs to no project.
fn start() -> String {
    std::env::home_dir().unwrap_or_default().to_string_lossy().into_owned()
}

impl HexApp {
    /// Asks where the settings go. The window with them is behind the question.
    pub(super) fn profile_export(&mut self) {
        self.subwindows_open_settings(SettingsPanelTab::Preferences);
        if self.settings_window().is_none_or(|panel| panel.profile().is_empty()) {
            self.set_status("Every setting and every shortcut is as it comes, so there is nothing to export", false);
            return;
        }
        let request = FileDialogRequest::save("Export Settings", start(), PROFILE_FILE);
        if let Some(path) = PlatformDialogs::save_file(&request) {
            self.profile_export_to(Path::new(&path));
        }
    }

    pub(super) fn profile_export_to(&mut self, path: &Path) {
        let Some(profile) = self.settings_window().map(|panel| panel.profile()) else { return };
        let written = profile.write().and_then(|text| DiskStorage.write(path, &text).map_err(|error| error.to_string()));
        match written {
            Ok(()) => self.set_status(format!("{} are in {}", Profile::count(profile.settings.len(), profile.keys.len()), path.display()), false),
            Err(error) => self.set_status(format!("The settings can't be written to {}: {error}", path.display()), true),
        }
    }

    pub(super) fn profile_import(&mut self) {
        self.subwindows_open_settings(SettingsPanelTab::Preferences);
        if let Some(path) = PlatformDialogs::open_file(&FileDialogRequest::open("Import Settings", start())) {
            self.preferences_state.profile = Some(PathBuf::from(path));
        }
    }

    /// Asks about a profile that was picked, once it is known which fonts and shells are here.
    pub(super) fn profile_tick(&mut self) {
        if self.preferences_state.profile.is_none() || !self.settings_window().is_some_and(|panel| panel.knows_choices()) {
            return;
        }
        let Some(path) = self.preferences_state.profile.take() else { return };
        let read = DiskStorage.read(&path).map_err(|error| error.to_string());
        let profile = match read.and_then(|text| Profile::read(&text).map_err(|error| error.to_string())) {
            Ok(profile) => profile,
            Err(error) => {
                self.set_status(format!("{} can't be read as settings: {error}", path.display()), true);
                return;
            }
        };
        let Some(changes) = self.settings_window().map(|panel| panel.changes_by(&profile)) else { return };
        let not_here = match changes.not_here.as_slice() {
            [] => String::new(),
            names => format!("\nThis computer can't have the same for {}.", names.join(", ")),
        };
        let name = name_of(&path);
        if changes.is_empty() && changes.turns_ai_on.is_some() {
            self.profile_take_in(changes, name);
            return;
        }
        if changes.is_empty() {
            self.set_status(format!("Nothing in {name} would change anything here.{}", not_here.replace('\n', " ")), false);
            return;
        }
        let count = Profile::count(changes.settings.len(), changes.keys.len());
        let says = format!("From {name}. What isn't listed stays as it is.{not_here}");
        let question = Question::new("settings.import", format!("Import {count}?"), says, ["Import", "Cancel"]).with_facts(changes.says.clone());
        self.ask_if(question, move |app| app.profile_take_in(changes, name));
    }

    /// Has what a file changes. AI that is off here goes on only if somebody agrees to that as well.
    fn profile_take_in(&mut self, mut changes: ProfileChanges, name: String) {
        let Some(turns_ai_on) = changes.turns_ai_on.take() else {
            if let Some(panel) = self.settings_window().filter(|_| !changes.is_empty()) {
                panel.take_in(&changes, &name);
            }
            return;
        };
        let says = format!("{name} turns on AI features, which are off in Hex. Agents can then run programs, and code is sent to the models that are set up.");
        let question = Question::careful("settings.import.ai", "Turn On AI Features?", says, ["Turn On", "Keep Off"]);
        self.ask(question, move |app, answer| {
            if answer == Some(0) {
                changes.settings.push(turns_ai_on);
            }
            app.profile_take_in(changes, name);
        });
    }
}

#[cfg(test)]
mod tests {
    use crate::app::shortcut_tests::{app, with_a_file};
    use crate::app::typing_tests::Window;
    use std::time::{Duration, Instant};

    /// Frames until something is asked or said.
    fn asked(window: &mut Window) -> Option<String> {
        let end = Instant::now() + Duration::from_secs(30);
        while app(window).preferences_state.profile.is_some() {
            assert!(Instant::now() < end, "the fonts and shells of this computer aren't found");
            window.frame();
            std::thread::sleep(Duration::from_millis(5));
        }
        app(window).asked()
    }

    #[test]
    fn settings_go_to_a_file_and_come_back_after_a_question() {
        let (mut window, folder) = with_a_file("profile");
        let file = folder.join("mine.hor");
        let hex = app(&mut window);
        hex.settings.borrow_mut().tab_size = 2;
        // The keys are written in the order that menus have, whichever one they come in.
        assert!(hex.keybindings.borrow_mut().rebind("file.save", "Ctrl+Alt+Shift+S", true));
        hex.subwindows_open_settings(crate::settings::SettingsPanelTab::Preferences);
        hex.preferences_refresh_panel();
        hex.profile_export_to(&file);
        let text = std::fs::read_to_string(&file).expect("the file");
        assert!(text.contains("tab_size: 2") && text.contains("Ctrl+Shift+Alt+S"), "{text}");

        hex.settings.borrow_mut().tab_size = 7;
        hex.keybindings.borrow_mut().reset_all();
        hex.preferences_refresh_panel();
        hex.preferences_state.profile = Some(file.clone());
        let question = asked(&mut window).expect("a question");
        assert!(question.starts_with("Import 1 setting and 1 shortcut?\nFrom mine.hor."), "{question}");
        assert!(question.contains("Editor \u{b7} Tab Size: 7 columns \u{2192} 2 columns"), "{question}");
        assert_eq!(app(&mut window).settings.borrow().tab_size, 7, "nothing happens before the answer");
        app(&mut window).answer("Cancel");
        assert_eq!(app(&mut window).settings.borrow().tab_size, 7);

        app(&mut window).preferences_state.profile = Some(file.clone());
        assert!(asked(&mut window).is_some());
        app(&mut window).answer("Import");
        window.frame();
        let hex = app(&mut window);
        assert_eq!(hex.settings.borrow().tab_size, 2);
        assert_eq!(hex.keybindings.borrow().shortcut_of("file.save"), Some("Ctrl+Shift+Alt+S"));

        // The same again asks nothing, and something else is told and changes nothing.
        hex.preferences_state.profile = Some(file.clone());
        assert_eq!(asked(&mut window), None);
        std::fs::write(&file, "let settings = {\n\teditor: {\n\t\ttab_size: ,\n").expect("half of a file");
        app(&mut window).preferences_state.profile = Some(file);
        assert_eq!(asked(&mut window), None);
        assert_eq!(app(&mut window).settings.borrow().tab_size, 2);
        drop(window);
        let _ = std::fs::remove_dir_all(folder);
    }

    /// A file that somebody gives away has no say in whether AI is on here.
    #[test]
    fn ai_that_is_off_goes_on_only_with_a_yes_of_its_own() {
        let (mut window, folder) = with_a_file("profile-ai");
        let file = folder.join("theirs.hor");
        let import = |window: &mut Window, text: &str| {
            std::fs::write(&file, text).expect("a file");
            app(window).preferences_state.profile = Some(file.clone());
            asked(window)
        };
        let set = |window: &mut Window| {
            let settings = app(window).settings.borrow();
            (settings.no_ai, settings.tab_size)
        };
        app(&mut window).settings.borrow_mut().no_ai = true;
        app(&mut window).settings.borrow_mut().tab_size = 7;
        app(&mut window).subwindows_open_settings(crate::settings::SettingsPanelTab::Preferences);
        app(&mut window).preferences_refresh_panel();
        let both = |size: u8| format!("let settings = {{\n    editor: {{\n        no_ai: false,\n        tab_size: {size},\n    }},\n}};\n");

        // It isn't in the list of what comes, and the second question is about nothing else.
        let first = import(&mut window, &both(2)).expect("a question");
        assert!(first.starts_with("Import 1 setting?") && !first.contains("AI"), "{first}");
        app(&mut window).answer("Import");
        let second = app(&mut window).asked().expect("a second question");
        assert!(second.starts_with("Turn On AI Features?") && second.contains("theirs.hor"), "{second}");
        assert_eq!(set(&mut window), (true, 7), "nothing happens before the answer");
        app(&mut window).answer("Keep Off");
        window.frame();
        assert_eq!(set(&mut window), (true, 2));

        // Whoever leaves the question hasn't agreed, and the rest of the file comes all the same.
        assert!(import(&mut window, &both(3)).is_some());
        app(&mut window).answer("Import");
        app(&mut window).leave_question();
        window.frame();
        assert_eq!(set(&mut window), (true, 3));

        // It alone is asked about at once, and a yes counts.
        let alone = import(&mut window, "let settings = { editor: { no_ai: false } };").expect("a question");
        assert!(alone.starts_with("Turn On AI Features?"), "{alone}");
        app(&mut window).answer("Turn On");
        window.frame();
        assert_eq!(set(&mut window), (false, 3));
        // To switch it off is a change like any other.
        let off = import(&mut window, "let settings = { editor: { no_ai: true } };").expect("a question");
        assert!(off.contains("Turn Off All AI Features"), "{off}");
        app(&mut window).answer("Import");
        window.frame();
        assert_eq!(set(&mut window), (true, 3));
        drop(window);
        let _ = std::fs::remove_dir_all(folder);
    }
}
