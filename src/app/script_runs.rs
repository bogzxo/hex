//! Hosts the window for how scripts are compiled and run, and says when `project.hor` keeps the project from running.

use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use horizon_ui::{FloatingWindow, WindowSize};

use super::HexApp;
use super::shell::{NoticeAction, NoticeSeverity, WorkspaceMode};
use super::windows::{Mounted, mount_window};
use crate::bridge::{AppAction, CommandDescriptor};
use crate::editor::write_atomic;
use crate::script_runs::{HEIGHT, Help, Place, ScriptRunsWindow, Trouble, file, in_short};

/// How often the file is looked at while something shows what it says.
const LOOK_EVERY: Duration = Duration::from_millis(500);

const OPEN: &str = "scripts.how_they_run";
const HELPS: [(&str, Help); 3] =
    [("scripts.rename_field", Help::Rename), ("scripts.open_project_file", Help::OpenFile), ("scripts.take_fields_out", Help::TakeUnknownOut)];

/// The Ui that has the window.
macro_rules! runs_ui {
    ($app:expr) => {
        match &mut $app.engine_state.out {
            Some(out) if $app.script_runs.is_with_the_engine => &mut out.ui,
            _ => &mut $app.ui,
        }
    };
}

#[derive(Default)]
pub(super) struct ScriptRunsState {
    window: Option<Mounted>,
    /// Whether it is in the window of the Engine.
    is_with_the_engine: bool,
    /// The file and its text, or why there is none, as the window shows it.
    shown: Option<(PathBuf, Result<String, String>)>,
    look_due: Option<Instant>,
    /// What was said about the file, which is taken back when it isn't true any more.
    said: Option<String>,
}

impl HexApp {
    pub(super) fn script_runs_commands() -> Vec<CommandDescriptor> {
        vec![CommandDescriptor {
            id: OPEN,
            label: "Run: Script Execution Settings...",
            category: "Run",
            shortcut: "",
            action: AppAction::RunCommand(OPEN.to_owned()),
        }]
    }

    pub(super) fn script_runs_command(&mut self, command: &str) -> bool {
        if command == OPEN {
            self.script_runs_open(Place::Run);
            return true;
        }
        let help = HELPS.iter().find(|(name, _)| *name == command);
        if let Some((_, help)) = help {
            self.script_runs_help(*help);
        }
        help.is_some()
    }

    /// Opens the window with the keyboard in the values for playing or for a finished build.
    pub(super) fn script_runs_open(&mut self, half: Place) {
        let here = self.engine_state.windows.at_work;
        if self.script_runs.is_with_the_engine != here
            && let Some(old) = self.script_runs.window.take()
        {
            runs_ui!(self).remove(old.frame);
        }
        self.script_runs.is_with_the_engine = here;
        let window = match self.script_runs.window {
            Some(window) => window,
            None => {
                let frame = FloatingWindow::new("Script Execution Settings")
                    .with_icon("settings_gear")
                    .with_size(WindowSize::Large)
                    .with_height(HEIGHT)
                    .with_body_padding(0.0)
                    .with_resizable(glam::vec2(480.0, 380.0));
                let window = mount_window(runs_ui!(self), frame, ScriptRunsWindow::default());
                self.script_runs.window = Some(window);
                window
            }
        };
        self.script_runs.shown = None;
        self.script_runs_look();
        if let Some(body) = runs_ui!(self).get_mut::<ScriptRunsWindow>(window.body) {
            body.open_at(half);
        }
        if here {
            self.engine_dialog_show(window);
        } else {
            self.window_show(window);
        }
    }

    /// The window of the Engine is gone, and this one with it if it was there.
    pub(super) fn script_runs_window_is_gone(&mut self) {
        if std::mem::take(&mut self.script_runs.is_with_the_engine) {
            self.script_runs.window = None;
        }
    }

    fn script_runs_file(&self) -> Option<PathBuf> {
        self.primary_root().map(|root| root.join("project.hor"))
    }

    /// Shows what the file says now, if that is something else than before.
    fn script_runs_look(&mut self) {
        self.script_runs.look_due = Some(Instant::now() + LOOK_EVERY);
        let path = self.script_runs_file().unwrap_or_default();
        let text = fs::read_to_string(&path).map_err(|error| match error.kind() {
            ErrorKind::NotFound => "This folder has no project.hor, where these values are kept.".to_owned(),
            _ => format!("{} can't be read: {error}", path.display()),
        });
        let now = Some((path, text));
        if self.script_runs.shown == now {
            return;
        }
        let trouble = now.as_ref().and_then(|(_, text)| file::trouble(text.as_deref().ok()?));
        if self.script_runs.said.is_some() && self.script_runs.said != trouble.map(|trouble| trouble.why) {
            self.script_runs_take_back();
        }
        let body = self.script_runs.window.and_then(|window| runs_ui!(self).get_mut::<ScriptRunsWindow>(window.body));
        if let (Some(body), Some((_, text))) = (body, &now) {
            let (rows, trouble) = match text {
                Ok(text) => file::read(text),
                Err(why) => {
                    let (rows, _) = file::read("");
                    (rows, Some(Trouble { why: why.clone(), is_locked: true, ..Trouble::default() }))
                }
            };
            body.show(rows, trouble);
            runs_ui!(self).request_redraw();
        }
        self.script_runs.shown = now;
        self.hidl_build_values_changed();
    }

    /// Once a frame.
    pub(super) fn script_runs_tick(&mut self) {
        let window = self.script_runs.window.filter(|window| {
            let ui = match &self.engine_state.out {
                Some(out) if self.script_runs.is_with_the_engine => &out.ui,
                _ => &self.ui,
            };
            ui.get::<FloatingWindow>(window.frame).is_some_and(FloatingWindow::is_open)
        });
        if window.is_none() && self.script_runs.said.is_none() {
            return;
        }
        if let Some(window) = window {
            let game = self.engine_child_id().is_some();
            let measured = self.engine_measured().filter(|_| game);
            let Some(body) = runs_ui!(self).get_mut::<ScriptRunsWindow>(window.body) else {
                return;
            };
            let (changes, help, is_news) = (body.take_changes(), body.take_help(), body.measure_game(game, measured));
            if is_news {
                runs_ui!(self).request_redraw();
            }
            if !changes.is_empty() {
                self.script_runs_write(|text| Ok((file::changed(text, &changes)?, "Saved in project.hor".to_owned())));
            }
            if let Some(help) = help {
                self.script_runs_help(help);
            }
        }
        if self.script_runs.look_due.is_none_or(|due| Instant::now() >= due) {
            self.script_runs_look();
        }
    }

    /// Puts a change into the file as it is now. What is open and not saved is never written over.
    fn script_runs_write(&mut self, change: impl FnOnce(&str) -> Result<(String, String), String>) {
        let Some(path) = self.script_runs_file() else {
            return;
        };
        let is_unsaved = self.with_editor(|editor| editor.tabs().iter().any(|tab| tab.is_dirty() && tab.path() == Some(&path)));
        self.mount_active_editor();
        let written = if is_unsaved {
            Err("it is open with changes that aren't saved. Save it first".to_owned())
        } else {
            fs::read_to_string(&path).map_err(|error| error.to_string()).and_then(|text| {
                let (new, said) = change(&text)?;
                if new != text {
                    write_atomic(&path, new.as_bytes()).map_err(|error| error.to_string())?;
                }
                Ok(said)
            })
        };
        match written {
            Ok(said) => self.set_status(said, false),
            Err(why) => self.set_status(format!("project.hor stays as it is: {why}"), true),
        }
        // Also after a mistake, for the window shows the value that was meant.
        self.script_runs.shown = None;
        self.script_runs_look();
    }

    fn script_runs_help(&mut self, help: Help) {
        if help != Help::OpenFile {
            self.script_runs_write(|text| file::mended(text, help));
            return;
        }
        let Some(path) = self.script_runs_file().filter(|path| path.is_file()) else {
            self.set_status("This folder has no project.hor", true);
            return;
        };
        let trouble = fs::read_to_string(&path).ok().and_then(|text| file::trouble(&text));
        let (line, column) = trouble.map_or((0, 0), |trouble| (trouble.line, trouble.column));
        if let Some(window) = self.script_runs.window {
            if self.script_runs.is_with_the_engine {
                self.engine_dialog_hide(window);
            } else {
                self.window_hide(window);
            }
        }
        // The other workspaces would cover the page.
        self.shell_switch_mode(WorkspaceMode::Dawn);
        self.queue.push(AppAction::OpenFileAt { path, line, column });
    }

    /// Says what is wrong with the file, with the buttons that mend it.
    fn script_runs_say(&mut self, trouble: Trouble) {
        self.script_runs_take_back();
        let command = |help: Help| HELPS.iter().find(|(_, of)| *of == help).map(|(name, _)| AppAction::RunCommand((*name).to_owned()));
        let actions = trouble.helps().filter_map(|help| Some(NoticeAction::new(help.label(&trouble), command(help)?)));
        let actions = actions.collect();
        self.shell_notify(NoticeSeverity::Error, trouble.why.clone(), actions);
        self.script_runs.said = Some(trouble.why);
    }

    fn script_runs_take_back(&mut self) {
        if let Some(said) = self.script_runs.said.take() {
            self.shell_take_back(&[said]);
        }
    }

    /// Tells it at once when a project is opened that has fields that no project has. Other mistakes the editor shows.
    pub(super) fn script_runs_opened(&mut self, root: &Path) {
        self.script_runs_take_back();
        let trouble = fs::read_to_string(root.join("project.hor")).ok().and_then(|text| file::trouble(&text));
        if let Some(trouble) = trouble.filter(|trouble| !trouble.unknown.is_empty()) {
            self.script_runs_say(trouble);
        }
    }

    /// How the scripts of a finished build run, for the places that build one.
    pub(super) fn script_runs_of_builds(&self) -> String {
        let text = self.script_runs_file().and_then(|path| fs::read_to_string(path).ok()).unwrap_or_default();
        in_short(&file::read(&text).0, Place::Build)
    }

    /// Whether `project.hor` keeps the project from being played and built, which is said then.
    pub(super) fn script_runs_refuse(&mut self) -> bool {
        let text = self.script_runs_file().and_then(|path| fs::read_to_string(path).ok());
        let trouble = text.and_then(|text| file::trouble(&text));
        let is_refused = trouble.is_some();
        if let Some(trouble) = trouble {
            self.script_runs_say(trouble);
        }
        is_refused
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::args::LaunchOptions;
    use crate::app::shortcut_tests::app;
    use crate::app::typing_tests::Window;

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
        assert!(app(&mut window).script_runs_refuse());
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
        assert!(!app(&mut window).script_runs_refuse());
        assert_eq!(said(&mut window), 0, "the message goes with the mistake");
        app(&mut window).session_shutdown();
        drop(window);
        let _ = fs::remove_dir_all(&folder);
    }

    #[test]
    fn the_window_changes_the_file_but_never_one_with_unsaved_changes() {
        let (mut window, folder) = opened("script-runs", &PROJECT.replace("histroy", "history"));
        let file = folder.join("game/project.hor");
        app(&mut window).dispatch(AppAction::RunCommand(OPEN.to_owned()));
        window.frame();
        let hex = app(&mut window);
        let body = hex.script_runs.window.expect("the window").body;
        // From 60 s to the next round number.
        let press = |window: &mut Window| {
            let hex = app(window);
            hex.ui.get_mut::<ScriptRunsWindow>(body).expect("its body").test_step("history", true);
            window.frame();
        };
        press(&mut window);
        let text = fs::read_to_string(&file).expect("the file");
        assert!(text.contains("run: { history: 70s }"), "{text}");

        app(&mut window).dispatch(AppAction::OpenFile(file.clone()));
        window.frame();
        app(&mut window).with_editor(|editor| editor.insert_text("// mine\n"));
        press(&mut window);
        assert_eq!(fs::read_to_string(&file).expect("the file"), text);
        assert!(app(&mut window).status.message.contains("Save it first"), "{}", app(&mut window).status.message);
        app(&mut window).session_shutdown();
        drop(window);
        let _ = fs::remove_dir_all(&folder);
    }
}
