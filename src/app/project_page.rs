//! The page "For <project>" of the settings, which shows `project.hor` and writes each change into it, and what is said when that
//! file keeps the project from running.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use super::HexApp;
use super::shell::{NoticeAction, NoticeSeverity, WorkspaceMode};
use crate::bridge::{AppAction, CommandDescriptor};
use crate::editor::write_atomic_if;
use crate::hidl_project::values::{Change, Help, Place, Trouble, file, in_short};
use crate::settings::SettingsPanelTab;

/// How often the file is looked at while something shows what it says.
const LOOK_EVERY: Duration = Duration::from_millis(500);
/// Most scenes that are offered to begin with.
const MOST_SCENES: usize = 500;

const PROJECT: &str = "hidl.project_settings";
pub(super) const SCRIPTS: &str = "scripts.how_they_run";
const HELPS: [(&str, Help); 3] =
    [("scripts.rename_field", Help::Rename), ("scripts.open_project_file", Help::OpenFile), ("scripts.take_fields_out", Help::TakeUnknownOut)];

#[derive(Default)]
pub(super) struct ProjectPageState {
    /// The file and its text as the page shows it, if there is one.
    shown: Option<(PathBuf, Option<String>)>,
    look_due: Option<Instant>,
    /// What was said about the file, which is taken back when it isn't true any more.
    said: Option<String>,
}

/// The scenes in the folder `scenes`, by their paths in the project.
fn scenes_of(root: &Path) -> Vec<String> {
    let (mut found, mut todo) = (vec![], vec![root.join("scenes")]);
    while let Some(folder) = todo.pop() {
        for entry in fs::read_dir(&folder).into_iter().flatten().flatten() {
            let path = entry.path();
            // A link could lead back into the folder it is in.
            if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                todo.push(path);
            } else if path.to_string_lossy().ends_with(".scene.hor")
                && found.len() < MOST_SCENES
                && let Ok(inside) = path.strip_prefix(root)
            {
                found.push(inside.to_string_lossy().replace('\\', "/"));
            }
        }
    }
    found.sort();
    found
}

impl HexApp {
    pub(super) fn project_page_commands() -> Vec<CommandDescriptor> {
        let one = |id: &'static str, label, category| CommandDescriptor {
            id,
            label,
            category,
            shortcut: "",
            action: AppAction::RunCommand(id.to_owned()),
        };
        vec![one(PROJECT, "Preferences: Project Settings...", "Preferences"), one(SCRIPTS, "Run: Script Configuration...", "Run")]
    }

    pub(super) fn project_page_command(&mut self, command: &str) -> bool {
        match command {
            PROJECT => self.project_page_open(Place::Project),
            SCRIPTS => self.project_page_open(Place::Run),
            _ => {
                let help = HELPS.iter().find(|(name, _)| *name == command);
                if let Some((_, help)) = help {
                    self.project_page_mend(*help);
                }
                return help.is_some();
            }
        }
        true
    }

    /// Opens the settings of the open project at what it is, or at how its scripts run.
    pub(super) fn project_page_open(&mut self, place: Place) {
        let Some(root) = self.primary_root() else {
            self.set_status("No folder open. Project settings are stored in the project folder.", true);
            return;
        };
        if place != Place::Project && !root.join("project.hor").is_file() {
            self.set_status("No project.hor in this folder. It contains the script configuration.", true);
            return;
        }
        self.engine_code_to_front();
        self.subwindows_open_settings(SettingsPanelTab::Preferences);
        self.project_page_look(true);
        if let Some(panel) = self.settings_window() {
            panel.open_project(place);
        }
    }

    fn project_page_file(&self) -> Option<PathBuf> {
        self.primary_root().map(|root| root.join("project.hor"))
    }

    /// Shows what the file says now, if that is something else than before.
    fn project_page_look(&mut self, refresh: bool) {
        self.project_page.look_due = Some(Instant::now() + LOOK_EVERY);
        if self.settings_window().is_some_and(|panel| panel.has_project_changes()) {
            return;
        }
        let Some(path) = self.project_page_file() else { return };
        let text = fs::read_to_string(&path).ok();
        let now = Some((path, text));
        if !refresh && self.project_page.shown == now {
            return;
        }
        let trouble = now.as_ref().and_then(|(_, text)| file::trouble(text.as_deref()?));
        if self.project_page.said.is_some() && self.project_page.said != trouble.map(|trouble| trouble.why()) {
            self.project_page_take_back();
        }
        if let Some((path, text)) = &now {
            let (text, scenes) = (text.clone(), path.parent().map(scenes_of).unwrap_or_default());
            if let Some(panel) = self.settings_window() {
                panel.show_project(text, scenes);
            }
        }
        self.project_page.shown = now;
        self.engine_publish_values_changed();
    }

    /// Looks at the file after the settings panel has handed over the changes from this frame.
    pub(super) fn project_page_tick(&mut self) {
        let is_open = self.subwindows_settings_is_open();
        if !is_open && self.project_page.said.is_none() {
            return;
        }
        if is_open {
            let game = self.engine_child_id().is_some();
            let measured = self.engine_measured().filter(|_| game);
            if let Some(panel) = self.settings_window() {
                panel.measure_game(game, measured);
            }
        }
        if self.project_page.look_due.is_none_or(|due| Instant::now() >= due) {
            self.project_page_look(false);
        }
    }

    #[cfg(test)]
    pub(super) fn project_page_look_is_due(&mut self) {
        self.project_page.look_due = Some(Instant::now() - LOOK_EVERY);
    }

    /// Writes what was changed on the page.
    pub(super) fn project_page_change(&mut self, changes: &[Change]) {
        let result = if self.project_page.shown.as_ref().is_some_and(|(path, _)| self.project_page_file().as_ref() != Some(path)) {
            self.project_page_look(true);
            Err("another project was opened before these settings could be saved".into())
        } else {
            self.project_page_write(|text| Ok((file::put(text, changes)?, String::new())))
        };
        if let Err(why) = result
            && let Some(panel) = self.settings_window()
        {
            panel.say_project_stays(&why);
        }
    }

    /// Puts a change into the file as it is now. What is open and not saved is never written over.
    fn project_page_write(&mut self, change: impl Fn(&str) -> Result<(String, String), String>) -> Result<String, String> {
        let path = self.project_page_file().ok_or("no folder is open")?;
        let is_unsaved = self.with_editor(|editor| editor.tabs().iter().any(|tab| tab.is_dirty() && tab.path() == Some(&path)));
        self.mount_active_editor();
        let written = if is_unsaved {
            Err("it has unsaved changes. Save it first".to_owned())
        } else {
            write_project(&path, change)
        };
        // Also after a mistake, for the page shows the value that was meant.
        self.project_page_look(true);
        written
    }

    pub(super) fn project_page_mend(&mut self, help: Help) {
        if help != Help::OpenFile {
            match self.project_page_write(|text| file::mended(text, help)) {
                Ok(said) => self.set_status(said, false),
                Err(why) => self.set_status(format!("Can't change project.hor: {why}"), true),
            }
            return;
        }
        let Some(path) = self.project_page_file().filter(|path| path.is_file()) else {
            self.set_status("No project.hor in this folder", true);
            return;
        };
        let trouble = fs::read_to_string(&path).ok().and_then(|text| file::trouble(&text));
        let (line, column) = trouble.map_or((0, 0), |trouble| (trouble.line, trouble.column));
        self.subwindows_close_settings();
        // The other workspaces would cover the page.
        self.shell_switch_mode(WorkspaceMode::Dawn);
        self.queue.push(AppAction::OpenFileAt { path, line, column });
    }

    /// Says what is wrong with the file, with the buttons that mend it.
    fn project_page_say(&mut self, trouble: &Trouble) {
        self.project_page_take_back();
        let command = |help: Help| HELPS.iter().find(|(_, of)| *of == help).map(|(name, _)| AppAction::RunCommand((*name).to_owned()));
        let actions = trouble.helps().filter_map(|help| Some(NoticeAction::new(help.label(trouble), command(help)?)));
        let actions = actions.collect();
        self.shell_notify(NoticeSeverity::Error, trouble.why(), actions);
        self.project_page.said = Some(trouble.why());
    }

    fn project_page_take_back(&mut self) {
        if let Some(said) = self.project_page.said.take() {
            self.shell_take_back(&[said]);
        }
    }

    /// Tells it at once when a project is opened that has fields that no project has. Other mistakes the editor shows.
    pub(super) fn project_page_opened(&mut self, root: &Path) {
        self.project_page_take_back();
        let trouble = fs::read_to_string(root.join("project.hor")).ok().and_then(|text| file::trouble(&text));
        if let Some(trouble) = trouble.filter(|trouble| !trouble.unknown.is_empty()) {
            self.project_page_say(&trouble);
        }
    }

    /// How the scripts of what is published from `root` run. Empty for another project than the one that the page shows.
    pub(super) fn project_page_of_builds(&self, root: &Path) -> String {
        let path = self.project_page_file().filter(|path| path.parent() == Some(root));
        let Some(text) = path.and_then(|path| fs::read_to_string(path).ok()) else { return String::new() };
        in_short(&file::read(&text, &[]).0, Place::Build)
    }

    /// Whether `project.hor` keeps the project from being run and built, which is said then.
    pub(super) fn project_page_refuse(&mut self) -> bool {
        let text = self.project_page_file().and_then(|path| fs::read_to_string(path).ok());
        let trouble = text.and_then(|text| file::trouble(&text));
        let is_refused = trouble.is_some();
        if let Some(trouble) = trouble {
            self.project_page_say(&trouble);
        }
        is_refused
    }
}

/// Rebases the requested fields when another writer changes the file while the replacement is prepared.
fn write_project(path: &Path, change: impl Fn(&str) -> Result<(String, String), String>) -> Result<String, String> {
    for _ in 0..3 {
        let text = fs::read_to_string(path).map_err(|error| error.to_string())?;
        let (new, said) = change(&text)?;
        if new == text || write_atomic_if(path, new.as_bytes(), |target| {
            Ok(fs::read(target)? == text.as_bytes())
        }).map_err(|error| error.to_string())? {
            return Ok(said);
        }
    }
    Err("another program kept changing the file. Try again".into())
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_project_write_reapplies_the_field_after_an_outside_write() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("project.hor");
        let original = "project { typing: checked }\n";
        let outside = "project { typing: checked, tags: [player] }\n";
        std::fs::write(&path, original).unwrap();
        let first = std::cell::Cell::new(true);
        super::write_project(&path, |text| {
            if first.replace(false) {
                assert_eq!(text, original);
                std::fs::write(&path, outside).unwrap();
            }
            Ok((text.replace("checked", "strict"), String::new()))
        }).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), outside.replace("checked", "strict"));
    }

    use super::*;
    use crate::app::args::LaunchOptions;
    use crate::app::shortcut_tests::app;
    use crate::app::typing_tests::Window;
    use horizon_hidl::Value;

    const PROJECT: &str = "project {\n    name: \"Yard\",\n    namespace: Yard,\n    version: 0.1.0,\n    entry: Yard.main,\n    run: { histroy: 60s },\n}\n";

    fn opened(name: &str, project: &str) -> (Window, PathBuf) {
        let folder = std::env::temp_dir().join(format!("hex-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(folder.join("game")).expect("a folder");
        fs::write(folder.join("game/project.hor"), project).expect("written");
        fs::write(folder.join("game/main.hor"), "func main() {}\n").expect("written");
        let mut hex = HexApp::new(LaunchOptions::default());
        hex.test_data_dir = Some(folder.join("data"));
        let mut window = Window(horizon::GameEngine::new(Default::default()));
        window.0.set_scene(hex);
        window.frame();
        app(&mut window).dispatch(AppAction::OpenFolder(folder.join("game")));
        for _ in 0..3 {
            window.frame();
        }
        (window, folder)
    }

    /// The folder can be worked in, only playing waits until the field is mended.
    #[test]
    fn a_project_with_an_unknown_field_opens_says_so_and_is_mended_by_a_click() {
        let (mut window, folder) = opened("unknown-field", PROJECT);
        let file = folder.join("game/project.hor");
        assert_eq!(app(&mut window).primary_root(), Some(folder.join("game")));
        let said = |window: &mut Window| app(window).shell_cards().into_iter().filter(|card| card.contains("histroy")).count();
        assert_eq!(said(&mut window), 1, "{:?}", app(&mut window).shell_cards());
        assert!(app(&mut window).project_page_refuse());
        app(&mut window).engine_run_again();
        assert!(app(&mut window).engine_child_id().is_none());
        for _ in 0..3 {
            window.frame();
        }
        assert_eq!(said(&mut window), 1, "it is said once");
        assert_eq!(fs::read_to_string(&file).expect("the file"), PROJECT, "nothing is changed without a click");

        app(&mut window).dispatch(AppAction::RunCommand("scripts.rename_field".to_owned()));
        window.frame();
        assert_eq!(fs::read_to_string(&file).expect("the file"), PROJECT.replace("histroy", "history"));
        assert!(!app(&mut window).project_page_refuse());
        assert_eq!(said(&mut window), 0, "the message goes with the mistake");
        app(&mut window).session_shutdown();
        drop(window);
        let _ = fs::remove_dir_all(&folder);
    }

    /// The page is the place of two windows that are gone, so both commands lead there.
    #[test]
    fn the_page_changes_the_file_but_never_one_with_unsaved_changes() {
        let project = PROJECT.replace("histroy", "history").replace("entry: Yard.main", "entry_scene: \"scenes/Main.scene.hor\"");
        let (mut window, folder) = opened("project-page", &project);
        let file = folder.join("game/project.hor");
        let text = || fs::read_to_string(&file).expect("the file");
        let section = |window: &mut Window| {
            let panel = app(window).settings_window().expect("the settings");
            (panel.scope(), panel.page().current_group().unwrap_or_default().to_owned())
        };
        for (command, part) in [(SCRIPTS, "Scripts"), (super::PROJECT, "Project")] {
            app(&mut window).dispatch(AppAction::RunCommand(command.to_owned()));
            window.frame();
            let (scope, group) = section(&mut window);
            assert_eq!(scope, crate::settings::SettingsScope::Workspace);
            assert!(group.starts_with(part), "{command} leads to {group}");
        }
        let enter = |window: &mut Window, key: &str, value: Value| {
            let panel = app(window).settings_window().expect("the settings");
            assert!(panel.page_mut().enter(key, value), "{key}");
            for _ in 0..3 {
                window.frame();
            }
        };
        let foot = |window: &mut Window| app(window).settings_window().expect("the settings").page().foot_says().0.to_owned();
        enter(&mut window, "run.history", Value::Number(70.0));
        assert!(text().contains("run: { history: 70s }"), "{}", text());
        assert_eq!(foot(&mut window), "Saved in project.hor, shared with everyone working on game");
        // A choice sets several at once.
        enter(&mut window, "run.how", Value::String("Performance".to_owned()));
        assert!(text().contains("history: 0s") && text().contains("snapshots: false"), "{}", text());
        // What makes no sense stays out of the file, with the reason.
        let before = text();
        enter(&mut window, "project.version", Value::String("new".to_owned()));
        assert_eq!(text(), before);
        assert!(foot(&mut window).contains("three numbers"), "{}", foot(&mut window));
        enter(&mut window, "project.save_folder", Value::String("a/b".to_owned()));
        assert_eq!(text(), before);
        assert!(foot(&mut window).contains("Can't change project.hor"), "{}", foot(&mut window));

        app(&mut window).dispatch(AppAction::OpenFile(file.clone()));
        window.frame();
        app(&mut window).with_editor(|editor| editor.insert_text("// mine\n"));
        enter(&mut window, "run.history", Value::Number(80.0));
        assert_eq!(text(), before);
        assert!(foot(&mut window).contains("Save it first"), "{}", foot(&mut window));
        let value = app(&mut window).settings_window().expect("the settings").page().value_of("run.history").cloned();
        // The choice of a build for performance has set it to none in the file.
        assert_eq!(value, Some(Value::Number(0.0)), "it shows what the file says");
        app(&mut window).session_shutdown();
        drop(window);
        let _ = fs::remove_dir_all(&folder);
    }

    /// A folder without a project of HIDL has settings of its own too, but nothing about scripts.
    #[test]
    fn a_folder_of_another_language_is_asked_nothing_about_scripts() {
        let (mut window, folder) = opened("no-project", PROJECT);
        fs::remove_file(folder.join("game/project.hor")).expect("removed");
        app(&mut window).dispatch(AppAction::RunCommand(super::PROJECT.to_owned()));
        for _ in 0..3 {
            window.frame();
        }
        let panel = app(&mut window).settings_window().expect("the settings");
        assert_eq!(panel.scope(), crate::settings::SettingsScope::Workspace);
        assert!(!panel.page().parts().iter().any(|part| part == "Scripts" || part == "Project"), "{:?}", panel.page().parts());
        app(&mut window).subwindows_close_settings();
        app(&mut window).dispatch(AppAction::RunCommand(SCRIPTS.to_owned()));
        window.frame();
        assert!(!app(&mut window).subwindows_settings_is_open());
        assert!(app(&mut window).status.message.contains("No project.hor"), "{}", app(&mut window).status.message);
        app(&mut window).session_shutdown();
        drop(window);
        let _ = fs::remove_dir_all(&folder);
    }
}
