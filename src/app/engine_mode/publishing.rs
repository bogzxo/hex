//! Publish Game. Horizon UI has the form and `crate::engine::publish` makes the package, and here the two come together. The run
//! belongs to Hex and not to the window, so it goes on while nobody looks, and also when the Engine workspace goes into a window of
//! its own.

use glam::Vec2;
use horizon_ui::file_browser::FileDialogRequest;
use horizon_ui::floating_window::WINDOW_CLOSING;
use horizon_ui::platform::PlatformDialogs;
use horizon_ui::publish::{PublishEvent, PublishForm};
use horizon_ui::{Action, FloatingWindow, WidgetId, WindowSize};

use super::window::{engine_ui, workspace_mut};
use crate::app::HexApp;
use crate::app::previews::open_external_url;
use crate::app::windows::{Mounted, mount_window};
use crate::bridge::AppAction;
use crate::engine::publish::run::{PLAY, Publishing, SHOW};
use crate::engine::publish::entry_scene;

const LEAST: Vec2 = Vec2::new(760.0, 470.0);

impl HexApp {
    pub(super) fn engine_publish_open(&mut self) {
        let Some(root) = self.engine_root() else {
            self.set_status("Open the game's folder first", true);
            return;
        };
        if let Some(view) = workspace_mut!(self)
            && !view.save()
        {
            self.set_status("Save the Engine document before publishing", true);
            return;
        }
        if self.script_runs_refuse() {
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
            let scene = entry_scene(&root);
            match &mut self.engine_state.publishing {
                Some(publishing) => publishing.begin(&root, scene),
                none => *none = Some(Publishing::new(&root, scene, self.tools.debug.waker())),
            }
            self.engine_publish_fill(window);
        }
        self.engine_dialog_show(window);
    }

    pub(super) fn engine_publish_frame() -> FloatingWindow {
        // A click outside must not put away what was chosen.
        FloatingWindow::new("Publish Game")
            .with_size(WindowSize::Large)
            .with_fixed_height(PublishForm::HEIGHT)
            .with_resizable(LEAST)
            .with_own_head()
            .with_dismiss_outside(false)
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
                    let says = format!("{} is still being published. Publish Game shows how far it is.", publishing.name());
                    self.set_status(says, false);
                }
                self.engine_dialog_hide(window);
            }
            PublishEvent::Place(id) => publishing.set_place(&id),
            PublishEvent::Folder(folder) => publishing.set_folder(&folder),
            PublishEvent::Choice(id, at) => publishing.set_choice(&id, at),
            PublishEvent::Publish => publishing.start(),
            PublishEvent::Stop => publishing.stop(),
            PublishEvent::Browse => {
                let request = FileDialogRequest::folder("Folder to Publish Into", publishing.whole_folder().to_string_lossy().into_owned());
                if let Some(folder) = PlatformDialogs::open_folder(&request) {
                    publishing.set_folder(&folder);
                }
            }
            PublishEvent::Press(id) if id == SHOW => {
                if let Some(product) = publishing.product().map(std::path::Path::to_path_buf) {
                    self.workspace_reveal_in_system(&[product]);
                }
            }
            PublishEvent::Press(id) if id == PLAY => {
                let played = publishing.serve().and_then(|address| open_external_url(&address).map(|()| address));
                match played {
                    Ok(address) => self.set_status(format!("The game is at {address} as long as Hex is open"), false),
                    Err(why) => self.set_status(format!("The game can't be opened in the browser. {why}"), true),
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

    /// Per frame, also while the window is closed. The form is only touched when there is something new.
    pub(super) fn engine_publish_tick(&mut self) {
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
