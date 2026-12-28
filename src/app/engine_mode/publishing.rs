//! Publish, for a game or for a HIDL program. Horizon UI has the form and `crate::engine::publish` makes the package, and here the two
//! come together. The run belongs to Hex and not to the window, so it goes on while nobody looks, and also when the Engine workspace
//! goes into a window of its own.

use std::path::{Path, PathBuf};

use glam::Vec2;
use horizon_ui::file_browser::FileDialogRequest;
use horizon_ui::floating_window::WINDOW_CLOSING;
use horizon_ui::publish::{PublishEvent, PublishForm};
use horizon_ui::{Action, FloatingWindow, WidgetId, WindowSize};

use super::window::{engine_ui, workspace_mut};
use crate::app::HexApp;
use crate::app::previews::open_external_url;
use crate::app::terminal::ProgramRun;
use crate::app::windows::{Mounted, mount_window};
use crate::bridge::AppAction;
use crate::engine::publish::program::Program;
use crate::engine::publish::run::{HOW, INSTALL, PLAY, Publishing, RUN, SHOW};
use crate::engine::publish::{Options, entry_scene};
use crate::hidl_project::values::Place;
use crate::tools::launch::ProgramCall;

const LEAST: Vec2 = Vec2::new(760.0, 470.0);
/// The terminal in which a published program runs.
const RUN_TAB: &str = "publish:run";

impl HexApp {
    /// What Publish makes a package of: the game or the program of the project that the open file is in, or the open file if it is a
    /// program of its own.
    pub(in crate::app) fn engine_publish_what(&self) -> Option<Options> {
        let game = |root: &Path, scene| Options { scene, ..Options::for_project(root) };
        let root = self.primary_root();
        // The Engine workspace is about the game of the folder, and one that names no scene yet begins with any.
        if self.engine_state.active || self.engine_state.windows.at_work {
            return root.map(|root| game(&root, entry_scene(&root)));
        }
        let file = self.editor.active_path();
        let around = file.and_then(|file| file.ancestors().skip(1).find(|folder| folder.join("project.hor").is_file()));
        for root in around.map(Path::to_path_buf).into_iter().chain(root) {
            if let Some(scene) = entry_scene(&root) {
                return Some(game(&root, Some(scene)));
            }
            if let Some(program) = Program::of_project(&root) {
                return Some(Options::for_program(program));
            }
        }
        file.and_then(Program::of_script).map(Options::for_program)
    }

    pub(super) fn engine_publish_open(&mut self) {
        let Some(options) = self.engine_publish_what() else {
            let says = match self.primary_root() {
                Some(_) => "Publish supports Horizon games and HIDL programs. Use Run Task for other builds.",
                None => "Open a Horizon game or a HIDL program first",
            };
            self.set_status(says, true);
            return;
        };
        if let Some(view) = workspace_mut!(self)
            && !view.save()
        {
            self.set_status("Can't publish: the open scene isn't saved", true);
            return;
        }
        if self.primary_root().as_ref() == Some(&options.root) && self.project_page_refuse() {
            return;
        }
        let window = match self.engine_state.publish {
            Some(window) => window,
            None => {
                let window = mount_window(engine_ui!(self), Self::engine_publish_frame(), PublishForm::new());
                self.engine_state.publish = Some(window);
                window
            }
        };
        if !self.engine_publish_is_shown(window) {
            let how = self.project_page_of_builds(&options.root);
            let wake = self.tools.debug.waker();
            match &mut self.engine_state.publishing {
                Some(publishing) => publishing.begin(options),
                none => *none = Some(Publishing::new(options, wake)),
            }
            if let Some(publishing) = self.engine_state.publishing.as_mut().filter(|publishing| !publishing.is_running()) {
                publishing.set_how(how);
            }
            self.engine_publish_fill(window);
        }
        self.engine_dialog_show(window);
    }

    pub(super) fn engine_publish_frame() -> FloatingWindow {
        // A click outside must not put away what was chosen.
        FloatingWindow::new("Publish")
            .with_size(WindowSize::Large)
            .with_fixed_height(PublishForm::HEIGHT)
            .with_resizable(LEAST)
            .with_own_head()
            .with_dismiss_outside(false)
    }

    /// Opens the window and publishes at once if it is a program. A game takes long and has more to choose.
    pub(super) fn engine_publish_program(&mut self) {
        self.engine_publish_open();
        let is_program = self.engine_state.publishing.as_ref().is_some_and(|publishing| publishing.runs_code_of().is_some());
        if is_program && self.engine_state.publish.is_some_and(|window| self.engine_publish_is_shown(window)) {
            self.engine_publish_start();
        }
    }

    /// The tests of a program run on the way, and so does what builds its plugins, so its folder has to be trusted.
    fn engine_publish_start(&mut self) {
        let Some(publishing) = &self.engine_state.publishing else { return };
        if let Some(place) = publishing.runs_code_of()
            && !self.tools_may_run("Publishing", &place, Self::engine_publish_start)
        {
            return;
        }
        // It reads the files and not the tabs.
        self.save_all_now();
        if let Some(publishing) = &mut self.engine_state.publishing {
            publishing.start();
        }
        if let Some(window) = self.engine_state.publish {
            self.engine_publish_fill(window);
        }
    }

    /// The project says something else than before of how the scripts run in what is published.
    pub(in crate::app) fn engine_publish_values_changed(&mut self) {
        let Some(root) = self.engine_state.publishing.as_ref().map(|publishing| publishing.root().to_path_buf()) else { return };
        let how = self.project_page_of_builds(&root);
        if let Some(publishing) = &mut self.engine_state.publishing {
            publishing.set_how(how);
        }
        if let Some(window) = self.engine_state.publish {
            self.engine_publish_fill(window);
        }
    }

    fn engine_publish_is_shown(&self, window: Mounted) -> bool {
        engine_ui!(ref self).get::<FloatingWindow>(window.frame).is_some_and(FloatingWindow::is_open)
    }

    fn engine_publish_fill(&mut self, window: Mounted) {
        let ui = engine_ui!(self);
        if let (Some(publishing), Some(form)) = (&mut self.engine_state.publishing, ui.get_mut::<PublishForm>(window.body)) {
            publishing.fill(form);
            ui.request_redraw();
        }
    }

    /// What the window has to say. `false` if `widget` is none of its.
    pub(in crate::app) fn engine_publish_action(&mut self, widget: WidgetId, action: &Action) -> bool {
        let Some(window) = self.engine_state.publish.filter(|window| widget == window.frame || widget == window.body) else { return false };
        match action {
            Action::Changed if widget == window.body => {
                let events = engine_ui!(self).get_mut::<PublishForm>(window.body).map(PublishForm::take_events).unwrap_or_default();
                for event in events {
                    self.engine_publish_event(window, event);
                }
                self.engine_publish_fill(window);
                true
            }
            Action::Custom(name) => name == WINDOW_CLOSING,
            _ => false,
        }
    }

    fn engine_publish_event(&mut self, window: Mounted, event: PublishEvent) {
        let Some(publishing) = &mut self.engine_state.publishing else { return };
        match event {
            PublishEvent::Close => {
                if publishing.is_running() {
                    let says = format!("Already publishing {}", publishing.name());
                    self.set_status(says, false);
                }
                self.engine_dialog_hide(window);
            }
            PublishEvent::Place(id) => publishing.set_place(&id),
            PublishEvent::Folder(folder) => publishing.set_folder(&folder),
            PublishEvent::Choice(id, at) => publishing.set_choice(&id, at),
            PublishEvent::Publish => self.engine_publish_start(),
            PublishEvent::Stop => publishing.stop(),
            PublishEvent::Browse => {
                let request = FileDialogRequest::folder("Select Output Folder", publishing.whole_folder().to_string_lossy().into_owned());
                self.pick(&request, |app, folder| {
                    if let Some(publishing) = &mut app.engine_state.publishing {
                        publishing.set_folder(&folder);
                    }
                });
            }
            PublishEvent::Press(id) if id == SHOW => {
                if let Some(product) = publishing.product().map(Path::to_path_buf) {
                    self.workspace_reveal_in_system(&[product]);
                }
            }
            PublishEvent::Press(id) if id == RUN => {
                let (name, product) = (publishing.name().to_owned(), publishing.product().map(Path::to_path_buf));
                if let Some(product) = product {
                    self.engine_dialog_hide(window);
                    self.engine_publish_run(name, &product);
                }
            }
            PublishEvent::Press(id) if id == HOW => {
                self.engine_dialog_hide(window);
                self.engine_code_to_front();
                self.project_page_open(Place::Build);
            }
            PublishEvent::Press(id) if id == INSTALL => {
                self.engine_dialog_hide(window);
                self.queue.push(AppAction::RunCommand("modules.install.hidl".to_owned()));
            }
            PublishEvent::Press(id) if id == PLAY => {
                let played = publishing.serve().and_then(|address| open_external_url(&address).map(|()| address));
                match played {
                    Ok(address) => self.set_status(format!("Serving the game at {address} until Hex closes"), false),
                    Err(why) => self.set_status(format!("Can't open the game in the browser: {why}"), true),
                }
            }
            PublishEvent::Press(id) => {
                if let Some((path, line, column)) = publishing.place_of(&id) {
                    self.engine_dialog_hide(window);
                    self.engine_leave();
                    self.queue.push(AppAction::OpenFileAt { path, line, column });
                }
            }
        }
    }

    /// Runs what was made as others will: from its own folder, and in a terminal, since it may write or ask something.
    fn engine_publish_run(&mut self, name: String, product: &Path) {
        let folder = product.parent().map_or_else(PathBuf::new, Path::to_path_buf);
        let call = ProgramCall { program: product.to_string_lossy().into_owned(), arguments: Vec::new() };
        let _ = self.terminal_with(|terminal| terminal.cancel_task(RUN_TAB));
        // It was made in a folder that is trusted.
        self.terminal_run_program(name, ProgramRun { call, environment: Vec::new() }, folder, RUN_TAB, true);
    }

    /// Per frame, also while the window is closed. The form is only touched when there is something new.
    pub(in crate::app) fn engine_publish_tick(&mut self) {
        let Some(publishing) = &mut self.engine_state.publishing else { return };
        let was_running = publishing.is_running();
        if !publishing.poll() {
            return;
        }
        let ended = publishing.result().filter(|_| was_running).map(|result| match result {
            Ok(report) => (format!("{} was published into {}", publishing.name(), report.output.display()), false),
            Err(why) => (format!("{} wasn't published. {why}", publishing.name()), true),
        });
        let Some(window) = self.engine_state.publish else { return };
        self.engine_publish_fill(window);
        if let Some((says, is_error)) = ended
            && !self.engine_publish_is_shown(window)
        {
            self.set_status(says, is_error);
        }
    }

    /// Where the window for publishing has the button or the row with this id.
    #[cfg(test)]
    pub(in crate::app) fn publish_button(&self, id: &str) -> Option<Vec2> {
        let window = self.engine_state.publish?;
        engine_ui!(ref self).get::<PublishForm>(window.body)?.place_of(id)
    }

    #[cfg(test)]
    pub(in crate::app) fn publish_how_far(&self) -> String {
        self.engine_state.publishing.as_ref().map_or_else(|| "not open".to_owned(), Publishing::how_far)
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::app::shortcut_tests::{app, with_a_file};

    const PROJECT: &str = "project {\n    name: \"Built\",\n    namespace: Built,\n    version: 0.1.0,\n    entry: Built.Main.main,\n}\n";

    /// It runs the tests of a program and builds its plugins, so it waits for the yes with and without the tests.
    #[test]
    fn a_program_waits_until_its_folder_is_trusted() {
        let (mut window, folder) = with_a_file("publish-trust");
        let hex = app(&mut window);
        fs::write(folder.join("project/project.hor"), PROJECT).expect("a project");
        assert!(hex.engine_run_command("hidl.build_center"));
        for tests in ["Run", "Skip"] {
            let publishing = hex.engine_state.publishing.as_mut().expect("the window is open");
            publishing.set_choice("tests", usize::from(tests == "Skip"));
            hex.tools_state.after_trust = None;
            hex.engine_publish_start();
            assert!(hex.tools_state.after_trust.is_some(), "{tests}");
            assert!(hex.engine_state.publishing.as_ref().is_some_and(|publishing| !publishing.is_running()), "{tests}");
        }
        drop(window);
        let _ = fs::remove_dir_all(folder);
    }

    /// The project around the open file comes before the folder, and what is neither a game nor a program isn't offered.
    #[test]
    fn publish_is_there_for_games_and_programs() {
        let (mut window, folder) = with_a_file("publish-what");
        let hex = app(&mut window);
        let root = folder.join("project");
        assert!(hex.engine_publish_what().is_none(), "there is only a file of Rust");
        assert!(hex.engine_run_command("engine.publish_game") && hex.engine_state.publishing.is_none());

        let what = |hex: &HexApp| hex.engine_publish_what().map(|options| (options.name, options.scene, options.program.is_some()));
        fs::write(root.join("project.hor"), PROJECT).expect("a project");
        assert_eq!(what(hex), Some(("Built".to_owned(), None, true)));
        fs::write(root.join("project.hor"), PROJECT.replace("entry: Built.Main.main", "entry_scene: \"scenes/Main.scene.hor\"")).expect("a game");
        assert_eq!(what(hex), Some(("Built".to_owned(), Some("scenes/Main.scene.hor".to_owned()), false)));
        fs::write(root.join("project.hor"), PROJECT.replace("    entry: Built.Main.main,\n", "")).expect("code for others");
        assert_eq!(what(hex), None);
        drop(window);
        let _ = fs::remove_dir_all(folder);
    }
}
