use super::*;
use crate::modules::ModuleId;
use crate::settings::Profile;
use crate::settings::keybindings::parse_keys_hor;
use horizon_input::{InputState, Modifiers};
use horizon_ui::settings::{DiskStorage, SettingKind};
use horizon_ui::{Ui, WidgetId};
use std::fs;

const PLACE: Rect = Rect { x: 0.0, y: 0.0, width: 1220.0, height: 800.0 };

/// The window over a folder of its own, with its files and a project in it.
struct Shown {
    ui: Ui,
    id: WidgetId,
    folder: PathBuf,
}

impl Shown {
    fn new(name: &str) -> Self {
        let folder = std::env::temp_dir().join(format!("hex-settings-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(folder.join("yard")).expect("a project");
        let files = SettingsFiles {
            storage: Rc::new(DiskStorage),
            settings: folder.join("settings.hor"),
            keys: folder.join("keys.hor"),
            secrets: Rc::new(crate::settings::UnavailableCredentialStore),
        };
        let panel = SettingsPanel::new(Rc::default(), Rc::default(), Some(files), ModuleRegistry::new());
        let mut ui = Ui::new();
        let id = ui.add(panel);
        ui.set_focus(Some(id));
        let mut shown = Self { ui, id, folder };
        shown.frame();
        shown
    }

    fn panel(&mut self) -> &mut SettingsPanel {
        self.ui.get_mut(self.id).expect("the settings")
    }

    fn input(&mut self, input: &InputState) {
        let _ = self.ui.update(input, PLACE, 1.0 / 60.0);
        let _ = self.ui.drain_actions().count();
    }

    /// What was changed is followed when the next frame comes.
    fn frame(&mut self) {
        self.input(&InputState::default());
        self.input(&InputState::default());
    }

    fn enter(&mut self, key: &str, value: Value) {
        assert!(self.panel().page_mut().enter(key, value), "{key}");
        self.frame();
    }

    fn click(&mut self, place: Rect) {
        for down in [true, false] {
            let mut input = InputState::default();
            input.push(InputEvent::moved(place.center()));
            input.push(InputEvent::mouse(horizon_input::MouseButton::Left, down, place.center()));
            self.input(&input);
        }
    }

    fn value(&mut self, key: &str) -> Value {
        self.panel().page().value_of(key).expect("a value").clone()
    }

    fn foot(&mut self) -> String {
        self.panel().page().foot_says().0.to_owned()
    }

    fn file(&self, name: &str) -> String {
        fs::read_to_string(self.folder.join(name)).unwrap_or_default()
    }

    /// Another page of its own, as if somebody pressed it there.
    fn open_project(&mut self) {
        let folder = self.folder.join("yard");
        let wrong = self.panel().settings.borrow_mut().load_workspace(Some(&folder), &DiskStorage);
        assert!(wrong.is_none());
        self.panel().refresh();
        self.frame();
    }
}

impl Drop for Shown {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.folder);
    }
}

fn word(said: &str) -> Value {
    Value::String(said.to_owned())
}

#[test]
fn a_change_counts_at_once_and_is_in_the_file() {
    let mut shown = Shown::new("change");
    assert_eq!(shown.foot(), "Saved to settings.hor");
    shown.enter("tab_size", Value::Number(3.0));
    assert_eq!(shown.panel().settings.borrow().tab_size, 3);
    assert!(shown.file("settings.hor").contains("tab_size: 3"), "{}", shown.file("settings.hor"));
    assert_eq!(shown.foot(), "Saved to settings.hor");
    assert_eq!(shown.panel().take_events(), [SettingsPanelEvent::SettingsChanged]);
    // Nothing was asked for since.
    shown.frame();
    assert!(!shown.panel().has_events());
}

#[test]
fn a_file_that_cannot_be_written_is_told_in_the_foot() {
    let mut shown = Shown::new("unwritten");
    fs::create_dir_all(shown.folder.join("settings.hor")).expect("a folder where the file has to be");
    shown.enter("minimap", Value::Bool(false));
    let events = shown.panel().take_events();
    assert!(events.iter().any(|event| matches!(event, SettingsPanelEvent::SaveFailed { .. })), "{events:?}");
    let (says, tone) = shown.panel().page().foot_says();
    assert!(tone == Tone::Danger && !says.contains("saved"), "{says}");
    // It still counts.
    assert!(!shown.panel().settings.borrow().minimap);
}

#[test]
fn a_project_has_settings_of_its_own() {
    let mut shown = Shown::new("project");
    assert!(shown.panel().page().scopes().0.is_empty(), "without a project there is nothing to choose");
    shown.open_project();
    let names: Vec<_> = shown.panel().page().scopes().0.to_vec();
    assert_eq!(names, ["User", "Project: yard"]);
    shown.panel().set_scope(SettingsScope::Workspace);
    shown.enter("tab_size", Value::Number(8.0));
    assert!(shown.file("yard/.hex/settings.hor").contains("tab_size: 8"));
    assert!(!shown.file("settings.hor").contains("tab_size"));
    assert_eq!(shown.foot(), "Saved to .hex/settings.hor");
    assert!(shown.panel().page().setting("module_hidl").is_none(), "a project has no say in what is installed");

    // For oneself it can be another one, and the page says which counts.
    shown.panel().set_scope(SettingsScope::User);
    shown.enter("tab_size", Value::Number(2.0));
    assert_eq!(shown.foot(), "User setting changed, but yard overrides it");
    let note = shown.panel().page().note_of.as_ref().expect("notes")("tab_size");
    assert_eq!(note.as_deref(), Some("Overridden in yard"));

    // Without the project its page has nothing to show.
    shown.panel().set_scope(SettingsScope::Workspace);
    let _ = shown.panel().settings.borrow_mut().load_workspace(None, &DiskStorage);
    shown.panel().refresh();
    assert_eq!(shown.panel().scope(), SettingsScope::User);
    assert_eq!(shown.value("tab_size"), Value::Number(2.0));
}

#[test]
fn everything_that_went_back_to_its_default_can_come_back() {
    let mut shown = Shown::new("defaults");
    shown.enter("tab_size", Value::Number(3.0));
    shown.enter("minimap", Value::Bool(false));
    shown.panel().take_events();
    shown.panel().reset_all();
    assert_eq!(shown.panel().settings.borrow().tab_size, HexSettings::default().tab_size);
    let said = SettingsPanelEvent::CanTakeBack { message: "2 settings reset to their defaults".to_owned() };
    assert_eq!(shown.panel().take_events(), [said]);
    shown.panel().take_back();
    let panel = shown.panel();
    assert_eq!((panel.settings.borrow().tab_size, panel.settings.borrow().minimap), (3, false));
    assert!(shown.file("settings.hor").contains("tab_size: 3"));
    // Once is enough.
    shown.enter("tab_size", Value::Number(5.0));
    shown.panel().take_back();
    assert_eq!(shown.panel().settings.borrow().tab_size, 5);
}

#[test]
fn ai_that_was_turned_off_stays_off_when_all_settings_are_reset() {
    let mut shown = Shown::new("ai-stays-off");
    shown.enter("no_ai", Value::Bool(true));
    shown.enter("tab_size", Value::Number(3.0));
    shown.panel().take_events();
    // As the menu of the page asks for it.
    shown.panel().page_mut().ask_reset_all();
    shown.frame();
    let settings = |shown: &mut Shown| {
        let settings = shown.panel().settings.borrow();
        (settings.no_ai, settings.tab_size)
    };
    assert_eq!(settings(&mut shown), (true, HexSettings::default().tab_size));
    assert_eq!(shown.value("no_ai"), Value::Bool(true));
    let said = SettingsPanelEvent::CanTakeBack { message: "1 setting reset to its default. AI features stay off.".to_owned() };
    assert!(shown.panel().take_events().contains(&said));
    assert!(shown.file("settings.hor").contains("no_ai: true"));
    shown.panel().take_back();
    assert_eq!(settings(&mut shown), (true, 3));

    // With nothing else to reset it says so too.
    shown.enter("tab_size", Value::Number(f64::from(HexSettings::default().tab_size)));
    shown.panel().take_events();
    shown.panel().page_mut().ask_reset_all();
    shown.frame();
    assert_eq!(shown.foot(), "AI features stay off.");
    // Its own row turns AI on again.
    assert!(shown.panel().page_mut().reset("no_ai"));
    shown.frame();
    assert!(!settings(&mut shown).0);
}

#[test]
fn a_look_of_ones_own_can_become_a_preset() {
    let mut shown = Shown::new("preset");
    let row = |shown: &mut Shown| shown.panel().page().setting(looks::PRESET).expect("the presets").clone();
    let usual = shown.value(looks::PRESET);
    assert!(usual != word("Custom") && row(&mut shown).buttons.is_empty(), "{usual:?}");
    // How large everything is belongs to the screen and to no preset.
    shown.enter("interface_size", Value::Number(1.3));
    assert_eq!(shown.value(looks::PRESET), usual);
    shown.enter("caret_glide", Value::Number(0.3));
    assert_eq!(shown.value(looks::PRESET), word("Custom"));
    assert_eq!(row(&mut shown).buttons, ["Save as Preset"]);
    let command = looks::pressed(&shown.panel().settings.borrow());
    assert_eq!(command, "appearance.save_preset:Custom Preset 1");
    let saved = appearance::save_preset(&mut shown.panel().settings.borrow_mut(), "Custom Preset 1", "match");
    assert!(saved.is_ok());
    shown.panel().refresh();
    assert_eq!(shown.value(looks::PRESET), word("Custom Preset 1"));
    assert_eq!(row(&mut shown).buttons, ["Delete"]);

    // Hex does the rest, so that it can be undone.
    shown.panel().take_events();
    shown.enter(looks::PRESET, usual.clone());
    let Value::String(usual) = usual else { panic!("a name") };
    assert_eq!(shown.panel().take_events(), [SettingsPanelEvent::Run(format!("appearance.preset:{usual}"))]);
}

fn host_choices_are_known() {
    let end = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while !host_choices().is_complete {
        assert!(std::time::Instant::now() < end, "the fonts and shells of this computer aren't found");
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

#[test]
fn the_page_is_made_once_more_when_the_fonts_are_known() {
    let mut shown = Shown::new("once");
    host_choices_are_known();
    for _ in 0..60 {
        shown.frame();
    }
    assert!(shown.panel().waits.is_none());
    assert_eq!(shown.panel().pages_made.get(), 2);
    let fonts = shown.panel().page().setting("code_font").expect("the font").choices.len();
    assert!(fonts > 1, "{fonts}");
}

#[test]
fn a_module_without_its_program_says_so() {
    let mut shown = Shown::new("module");
    let note = |shown: &mut Shown| shown.panel().page().note_of.as_ref().expect("notes")("module_hidl");
    assert_eq!(note(&mut shown), None);
    let mut modules = ModuleRegistry::new();
    modules.set_missing(ModuleId::Hidl);
    shown.panel().set_modules(modules);
    assert_eq!(note(&mut shown).as_deref(), Some("not installed"));
    let row = shown.panel().page().setting("module_hidl").expect("HIDL").clone();
    assert!(row.buttons.is_empty() && row.help.contains("Reinstall Hex"), "{}", row.help);
    shown.enter("module_hidl", Value::Bool(false));
    assert!(!shown.panel().settings.borrow().module_enabled("hidl"));
}

#[test]
fn the_shortcuts_are_one_press_away_and_lead_back() {
    let mut shown = Shown::new("way");
    let button = shown.panel().page().foot_button(PLACE, SHORTCUTS).expect("a button");
    shown.click(button);
    assert_eq!(shown.panel().tab(), SettingsPanelTab::KeyboardShortcuts);
    let escape = |shown: &mut Shown| {
        let mut input = InputState::default();
        input.push(InputEvent::key(Key::Escape, true));
        shown.input(&input);
    };
    escape(&mut shown);
    assert_eq!(shown.panel().tab(), SettingsPanelTab::Preferences);
    assert!(!shown.panel().has_events());
    // Opened by themselves they close the window.
    shown.panel().set_tab(SettingsPanelTab::KeyboardShortcuts);
    escape(&mut shown);
    assert_eq!(shown.panel().take_events(), [SettingsPanelEvent::CloseRequested]);
}

#[test]
fn keys_go_to_another_command_after_a_question() {
    let mut shown = Shown::new("keys");
    shown.panel().set_tab(SettingsPanelTab::KeyboardShortcuts);
    let key = |shown: &mut Shown, command: &str| {
        shown.panel().keybindings.borrow().shortcut_of(command).expect("a command").to_owned()
    };
    // Nobody has these.
    shown.panel().give("file.save_as", "Ctrl+Alt+F9");
    assert_eq!(key(&mut shown, "file.save_as"), "Ctrl+Alt+F9");
    assert!(shown.file("keys.hor").contains("Ctrl+Alt+F9"));
    assert_eq!(shown.panel().take_events(), [SettingsPanelEvent::KeybindingsChanged]);

    // Save has these.
    shown.panel().give("file.save_as", "Ctrl+S");
    assert!(shown.panel().shortcuts().is_asking());
    assert_eq!(key(&mut shown, "file.save_as"), "Ctrl+Alt+F9", "nothing happens before the answer");
    shown.frame();
    let mut input = InputState::default();
    // The first answer has the keyboard, and takes them from the other.
    input.push(InputEvent::key(Key::Enter, true));
    shown.input(&input);
    assert_eq!((key(&mut shown, "file.save_as"), key(&mut shown, "file.save")), ("Ctrl+S".to_owned(), String::new()));
    let saved = parse_keys_hor(&shown.file("keys.hor")).expect("the keys");
    assert_eq!(saved.len(), 2, "{saved:?}");

    // All of them go back, and come again.
    shown.panel().take_events();
    shown.panel().put_back_all();
    assert_eq!(key(&mut shown, "file.save"), "Ctrl+S");
    let said = SettingsPanelEvent::CanTakeBack { message: "2 shortcuts reset to their defaults".to_owned() };
    assert!(shown.panel().take_events().contains(&said));
    shown.panel().take_back();
    assert_eq!(key(&mut shown, "file.save_as"), "Ctrl+S");
}

#[test]
fn the_rows_say_whose_keys_they_are_and_where_they_count() {
    let mut keys = Keybindings::default();
    keys.set_extension_keys(vec![crate::settings::ExtensionShortcut {
        extension: "Vim".to_owned(),
        name: "Leave Insert Mode".to_owned(),
        key: "Ctrl+[".to_owned(),
    }]);
    assert!(keys.rebind("file.save_as", "Ctrl+Alt+S", true));
    let rows = keys::rows(&keys);
    let of = |id: &str| rows.iter().find(|row| row.id == id).unwrap_or_else(|| panic!("{id} has no row"));
    assert_eq!(of("file.save_as").from, horizon_ui::shortcuts::KeysFrom::Own);
    assert_eq!(of("file.save").from, horizon_ui::shortcuts::KeysFrom::Program);
    assert_eq!(of("code_server.go_to_definition").place, "in code");
    assert_eq!(of("menus.command_palette").place, "");
    assert_eq!(of("code_server.format_document").keys, ["Shift+Alt+F", "Ctrl+K Ctrl+D"]);
    let added = of("Vim/Leave Insert Mode");
    assert_eq!(added.fixed.as_deref(), Some("Defined by the extension Vim"));
}

#[test]
fn keys_that_were_given_back_are_those_of_the_layer() {
    let mut keys = Keybindings::default();
    keys.apply_layer(true, true);
    let of_layer = keys.shortcut_of("menus.explorer").expect("a command").to_owned();
    assert_eq!(of_layer, "Ctrl+Alt+L");
    assert!(keys.rebind("menus.explorer", "Ctrl+Alt+F9", true));
    assert_eq!(keys.hand_keys().len(), 1);
    assert!(keys.reset_command("menus.explorer"));
    assert_eq!(keys.shortcut_of("menus.explorer"), Some("Ctrl+Alt+L"));
    assert!(keys.hand_keys().is_empty());
}

#[test]
fn ctrl_s_saves_the_settings_and_not_the_file_behind_them() {
    let mut shown = Shown::new("ctrl-s");
    let mut input = InputState::default();
    input.push(InputEvent::Modifiers(Modifiers { control: true, super_key: cfg!(target_os = "macos"), ..Modifiers::default() }));
    input.push(InputEvent::key(Key::S, true));
    shown.input(&input);
    assert_eq!(shown.panel().page().search_text(), "");
    assert_eq!(shown.foot(), "Saved to settings.hor");
}

fn press(shown: &mut Shown, row: &str, button: &str) {
    let page = shown.panel().access_node(PLACE).expect("the settings");
    let row = page.find(horizon_ui::accessibility::Role::Group, row).unwrap_or_else(|| panic!("no row {row}"));
    let place = row.children.iter().find(|child| child.name == button).unwrap_or_else(|| panic!("no {button}")).bounds;
    shown.click(place);
}

#[test]
fn a_search_finds_what_is_set_on_other_pages() {
    let mut shown = Shown::new("links");
    for (typed, key) in [
        ("keyboard shortcuts", links::SHORTCUTS),
        ("keybindings", links::SHORTCUTS),
        ("plugins", "link.extensions"),
        ("settings.hor", "link.settings_file"),
        ("export", "link.profile"),
    ] {
        shown.panel().page_mut().set_search(typed);
        assert!(shown.panel().page().keys_shown().iter().any(|shown| shown == key), "{typed}");
    }
    shown.panel().page_mut().set_search("keyboard shortcuts");
    assert_eq!(shown.panel().page().keys_shown().first().map(String::as_str), Some(links::SHORTCUTS), "a name before a word in a sentence");
    shown.frame();
    press(&mut shown, "Keyboard Shortcuts", "Open");
    assert_eq!(shown.panel().tab(), SettingsPanelTab::KeyboardShortcuts);
    shown.panel().set_tab(SettingsPanelTab::Preferences);
    shown.panel().take_events();
    shown.panel().page_mut().set_search("export");
    shown.frame();
    press(&mut shown, "Export and Import", "Import...");
    assert_eq!(shown.panel().take_events(), [SettingsPanelEvent::Run("settings.import".to_owned())]);
}

#[test]
fn a_profile_is_looked_at_before_it_changes_anything_and_can_be_taken_back() {
    let mut from = Shown::new("profile-from");
    from.enter("theme_mode", word("light"));
    from.enter("tab_size", Value::Number(2.0));
    from.enter("bell", word("none"));
    from.enter("debugger_path", word("D:/mine/debugger"));
    from.enter("tools_for_other_programs", Value::Bool(!HexSettings::default().tools_for_other_programs));
    from.panel().settings.borrow_mut().set_edit_predictions_api_key("sk-very-secret");
    from.panel().page_mut().refresh();
    assert!(from.panel().keybindings.borrow_mut().rebind("file.save", "Ctrl+Alt+S", true));
    let text = from.panel().profile().write().expect("a text");
    for gone in ["very-secret", "D:/mine", "tools_for_other_programs", "api_key"] {
        assert!(!text.contains(gone), "{gone} is in\n{text}");
    }

    let mut to = Shown::new("profile-to");
    to.enter("tab_size", Value::Number(8.0));
    to.enter("wrap_code", Value::Bool(true));
    to.panel().take_events();
    let profile = Profile::read(&text).expect("a profile");
    let changes = to.panel().changes_by(&profile);
    let says: Vec<_> = changes.says.iter().map(|(name, says)| format!("{name}: {says}")).collect();
    // These settings are the ones without a file, which are dark. Only a new profile follows the system.
    assert!(says.contains(&"Appearance \u{b7} Theme Mode: Dark \u{2192} Light".to_owned()), "{says:?}");
    assert!(says.contains(&"Editor \u{b7} Tab Size: 8 columns \u{2192} 2 columns".to_owned()), "{says:?}");
    assert!(says.contains(&"Terminal \u{b7} Bell: Flash \u{2192} None".to_owned()), "{says:?}");
    assert!(says.iter().any(|says| says.contains(&crate::settings::keys_shown("Ctrl+S \u{2192} Ctrl+Alt+S"))), "{says:?}");
    assert_eq!((changes.settings.len(), changes.keys.len(), says.len()), (3, 1, 4));
    assert_eq!(to.value("tab_size"), Value::Number(8.0), "looking changes nothing");
    assert!(!to.panel().has_events());

    to.panel().take_in(&changes, "hex-profile.hor");
    to.frame();
    assert_eq!((to.value("tab_size"), to.value("bell"), to.value("wrap_code")), (Value::Number(2.0), word("none"), Value::Bool(true)));
    assert!(to.file("settings.hor").contains("tab_size: 2"), "it is saved at once");
    assert_eq!(parse_keys_hor(&to.file("keys.hor")).expect("the keys"), [("file.save".to_owned(), "Ctrl+Alt+S".to_owned())]);
    let said = to.panel().take_events().into_iter().find_map(|event| match event {
        SettingsPanelEvent::CanTakeBack { message } => Some(message),
        _ => None,
    });
    assert_eq!(said.as_deref(), Some("3 settings and 1 shortcut imported from hex-profile.hor"));
    assert!(to.panel().changes_by(&profile).is_empty(), "a second time there is nothing left to do");

    to.panel().take_back();
    to.frame();
    assert_eq!((to.value("tab_size"), to.value("bell")), (Value::Number(8.0), word("flash")));
    assert!(to.panel().keybindings.borrow().hand_keys().is_empty());
}

/// Somebody reads these who doesn't build Hex.
#[test]
fn every_row_says_what_it_does_and_every_number_what_it_counts() {
    let mut shown = Shown::new("words");
    let mut wrong = Vec::new();
    for setting in shown.panel().page().settings() {
        let (key, says) = (&setting.key, &setting.help);
        if says.is_empty() || says.chars().count() > 170 {
            wrong.push(format!("{key} says {says:?}"));
        }
        if matches!(setting.kind, SettingKind::Number | SettingKind::Whole) && setting.unit.is_empty() {
            wrong.push(format!("{key} counts nothing"));
        }
        for word in ["authored", "multiplier", "(0", "clamp", "boolean", "e.g.", "i.e.", "px/s", "seconds"] {
            if says.contains(word) {
                wrong.push(format!("{key} says {word}: {says}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

const GAME: &str = "project {\n    name: \"Yard\",\n    namespace: Yard,\n    version: 0.1.0,\n    entry_scene: \"scenes/Main.scene.hor\",\n    \
    run: { history: 0s },\n}\n";

/// The page of a project whose file says this.
fn shown_project(name: &str, text: &str) -> Shown {
    let mut shown = Shown::new(name);
    shown.open_project();
    shown.panel().show_project(Some(text.to_owned()), vec!["scenes/Main.scene.hor".to_owned()]);
    shown.panel().open_project(Place::Run);
    shown.frame();
    shown
}

fn changes(shown: &mut Shown) -> Vec<String> {
    let told = |event| if let SettingsPanelEvent::Project(changes) = event { changes } else { vec![] };
    let all = shown.panel().take_events().into_iter().flat_map(told);
    all.map(|change| format!("{:?} {} {}", change.place, change.name, change.text.as_deref().unwrap_or("out"))).collect()
}

#[test]
fn the_page_of_a_project_has_the_rows_that_do_something_for_it() {
    let mut shown = shown_project("project-rows", GAME);
    let parts = shown.panel().page().parts();
    assert_eq!(parts[..2], ["Project", "Scripts"]);
    assert_eq!(shown.panel().page().current_group(), Some(project::WORK));
    let sections = |shown: &mut Shown| shown.panel().page().sections().to_vec();
    assert!(sections(&mut shown).iter().any(|section| section.ends_with("Published Game")));
    assert!(sections(&mut shown).iter().any(|section| section == project::MAY));
    let limits = |shown: &mut Shown| shown.panel().page().settings().iter().any(|row| row.key == "project.limits");
    assert!(!limits(&mut shown), "a game has no choice but the one switch");
    // Performance but for the snapshots.
    assert_eq!(shown.value("run.how"), word("Custom"));
    assert_eq!(shown.panel().page().disabled_reason("run.history_memory").as_deref(), Some("recording is off"));

    let program = GAME.replace("entry_scene: \"scenes/Main.scene.hor\"", "entry: Yard.main").replace("0s", "30s");
    shown.panel().show_project(Some(program), vec![]);
    shown.frame();
    assert!(sections(&mut shown).iter().any(|section| section.ends_with("Published Program")), "{:?}", sections(&mut shown));
    assert!(limits(&mut shown));
    let said = |setting: &horizon_ui::settings::UiSetting| format!("{} {}", setting.title, setting.help);
    let texts = shown.panel().page().settings().iter().filter(|one| project::is_key(&one.key)).map(said).collect::<Vec<_>>();
    // The one it has written there stays to be seen.
    let about_games: Vec<_> = texts.iter().filter(|text| text.contains("game") || text.contains("player")).collect();
    assert!(about_games.is_empty(), "{about_games:?}");

    // Without a file of its own there is only what Hex has for every folder.
    shown.panel().show_project(None, vec![]);
    shown.frame();
    assert!(!shown.panel().page().parts().iter().any(|part| part == "Scripts"));
}

/// The program asks for no frame of its own when it gives the page something else.
#[test]
fn what_the_program_puts_on_the_page_is_drawn_and_nothing_else() {
    let mut shown = shown_project("draws", GAME);
    let is_drawn = |shown: &mut Shown| {
        shown.frame();
        let is_drawn = shown.ui.needs_redraw();
        shown.ui.draw(&mut horizon_graphics::Canvas::new(), 1.0);
        is_drawn
    };
    // The page is made once more when the fonts of this computer are known. What came with it is drawn before the first look.
    host_choices_are_known();
    (0..60).for_each(|_| _ = is_drawn(&mut shown));
    assert!(!is_drawn(&mut shown), "nothing changed");
    shown.panel().measure_game(false, None);
    assert!(!is_drawn(&mut shown), "the same as before");
    shown.panel().measure_game(true, None);
    assert!(is_drawn(&mut shown), "a game runs now");
    shown.panel().open_project(Place::Project);
    assert!(is_drawn(&mut shown), "another place of the page");
}

#[test]
fn a_change_of_the_project_is_told_and_what_makes_no_sense_is_not() {
    let mut shown = shown_project("project-changes", GAME);
    shown.panel().take_events();
    shown.enter("run.how", word("Full History"));
    assert_eq!(changes(&mut shown), ["Run history 120s", "Run history_memory 1024"]);
    assert_eq!(shown.value("run.history"), Value::Number(120.0));
    shown.enter("project.authors", word("Ada \"the\" first"));
    assert_eq!(changes(&mut shown), [r#"Project authors "Ada \"the\" first""#]);
    shown.enter("project.version", word("one"));
    assert_eq!(changes(&mut shown), Vec::<String>::new());
    assert_eq!(shown.value("project.version"), word("0.1.0"));
    shown.frame();
    assert!(shown.foot().contains("three numbers"), "{}", shown.foot());
    // A project may have any name.
    shown.enter("project.name", word("Ada's Yard"));
    assert_eq!(changes(&mut shown), [r#"Project name "Ada's Yard""#]);
    assert!(shown.foot().contains("Saved"), "{}", shown.foot());
    // Going back to what is usual takes it out of the file.
    assert!(shown.panel().page_mut().reset("run.history"));
    shown.frame();
    assert_eq!(changes(&mut shown), ["Run history out"]);
    assert!(!shown.panel().page_mut().reset("project.name"), "nobody loses the name of a project by a reset");
}

#[test]
fn a_program_can_be_held_to_what_it_needs() {
    let mut shown = shown_project("project-uses", &GAME.replace("entry_scene: \"scenes/Main.scene.hor\"", "entry: Yard.main"));
    shown.panel().take_events();
    assert_eq!(shown.value("project.limits"), word("anything"));
    shown.enter("project.limits", word("chosen"));
    assert_eq!(changes(&mut shown), ["Project uses [ui, clock, entropy]"]);
    shown.enter("project.uses", Value::Array(vec![word("fs")]));
    assert_eq!(changes(&mut shown), ["Project uses [fs]"]);
    shown.enter("project.limits", word("anything"));
    assert_eq!(changes(&mut shown), ["Project uses out"]);
}

/// Files, web pages and other programs don't exist in a game, so web sockets are a switch and no choice of eight.
#[test]
fn a_game_has_one_switch_for_servers() {
    let mut shown = shown_project("project-net", GAME);
    shown.panel().take_events();
    assert_eq!(shown.value("project.uses"), Value::Bool(false));
    shown.enter("project.uses", Value::Bool(true));
    assert_eq!(changes(&mut shown), ["Project uses [net]"]);
    assert_eq!(shown.value("project.uses"), Value::Bool(true));
    assert!(shown.panel().page_mut().reset("project.uses"));
    shown.frame();
    assert_eq!(changes(&mut shown), ["Project uses out"]);

    // What means nothing in a game stays until the person takes it out.
    shown.panel().show_project(Some(GAME.replace("    run:", "    uses: [fs, net],\n    run:")), vec![]);
    shown.frame();
    assert_eq!(shown.value("project.uses"), Value::Bool(true));
    shown.enter("project.uses", Value::Bool(false));
    assert_eq!(changes(&mut shown), ["Project uses [fs]"]);
}

#[test]
fn the_foot_is_about_the_file_that_is_shown_and_mends_it() {
    let mut shown = shown_project("project-foot", GAME);
    assert_eq!(shown.foot(), "Saved in project.hor, shared with everyone working on yard");
    shown.panel().page_mut().go_to("Editor · Text");
    shown.frame();
    assert_eq!(shown.foot(), "Saved to .hex/settings.hor");
    shown.panel().open_project(Place::Run);
    shown.panel().show_project(Some(GAME.replace("history", "histroy")), vec![]);
    shown.frame();
    assert!(shown.foot().contains("run.histroy") || shown.foot().contains("histroy"), "{}", shown.foot());
    shown.panel().take_events();
    let mends = shown.panel().page().foot_button(PLACE, HELPS).expect("a button that mends it");
    shown.click(mends);
    assert_eq!(shown.panel().take_events(), [SettingsPanelEvent::MendProject(Help::Rename)]);
    // Nothing is shown of a file that can't be read, not even what would be usual.
    shown.panel().show_project(Some("project {".to_owned()), vec![]);
    shown.frame();
    assert!(!shown.panel().page().parts().iter().any(|part| part == "Scripts"));
    assert!(shown.foot().starts_with("project.hor: "), "{}", shown.foot());
}
