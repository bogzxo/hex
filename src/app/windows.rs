//! Every floating window of Hex: a `horizon-ui` [`FloatingWindow`] frame whose body is the
//! window's own widget, all ordered by one [`WindowStack`](horizon_ui::WindowStack).
//!
//! The frame owns the header, the scrim, the enter and leave motion, `Escape`, the click outside
//! and the focus trap, so a window only draws its contents. No window sets its own z.

use horizon_core::Origin;
use horizon_layout::{Fill, Style};
use horizon_ui::{FloatingWindow, Ui, Widget, WidgetId};

use super::HexApp;
use super::navigation::PICKER_Z;

/// Dialogs that are not windows start here: above every window the stack can hold.
const POPUP_Z: i32 = horizon_ui::floating_window::WINDOW_STACK_Z + 1_000;
/// Sheets that ask before something is lost.
pub(super) const SHEET_Z: i32 = POPUP_Z + 1_000;
/// Toasts stay readable over everything but the pickers.
pub(super) const TOAST_Z: i32 = SHEET_Z + 1_000;

/// A floating window on the root UI: the frame the stack orders and the widget it holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Mounted {
    pub(crate) frame: WidgetId,
    pub(crate) body: WidgetId,
}

/// Puts `body` into `frame` on the root of `ui`, hidden until it is opened.
pub(crate) fn mount_window(ui: &mut Ui, mut frame: FloatingWindow, body: impl Widget) -> Mounted {
    // It is only there. Until it is shown it doesn't count as open.
    frame.close();
    let frame = ui.add(frame);
    let fill = || Style {
        anchor: Origin::TopLeft,
        pivot: Some(Origin::TopLeft),
        fill: Fill::Both,
        ..Style::default()
    };
    ui.set_style(frame, fill());
    let body = ui.add_child(frame, body);
    ui.set_style(body, fill());
    ui.set_visible(frame, false);
    Mounted { frame, body }
}

impl HexApp {
    /// The z for a dialog that is opening: above every window and every dialog open now.
    pub(super) fn popup_next_z(&self) -> i32 {
        self.ui
            .roots()
            .iter()
            .copied()
            .filter(|&id| self.ui.is_modal(id) && self.ui.is_visible(id))
            .filter_map(|id| self.ui.z(id))
            .filter(|z| (POPUP_Z..SHEET_Z).contains(z))
            .max()
            .map_or(POPUP_Z, |z| (z + 2).min(SHEET_Z - 1))
    }

    /// Opens the window on top of the others, or raises it, with the keyboard in its contents.
    pub(super) fn window_show(&mut self, window: Mounted) {
        self.windows.open(&mut self.ui, window.frame);
        self.ui.set_focus(Some(window.body));
        self.ui.request_redraw();
    }

    /// Starts the window's leave.
    pub(super) fn window_hide(&mut self, window: Mounted) {
        if self.windows.close(&mut self.ui, window.frame) {
            self.ui.request_redraw();
        }
    }

    /// What somebody wants of what is in a window. Its contents are only touched if there is something, since a view is built and
    /// drawn anew after that.
    pub(super) fn window_wants<V: Widget, W>(&mut self, window: Option<Mounted>, has: fn(&V) -> bool, take: fn(&mut V) -> Vec<W>) -> Vec<W> {
        let Some(body) = window.map(|window| window.body).filter(|body| self.ui.get::<V>(*body).is_some_and(has)) else {
            return Vec::new();
        };
        self.ui.get_mut::<V>(body).map(take).unwrap_or_default()
    }

    /// Whether the window is open. A window on its way out is not.
    pub(super) fn window_is_open(&self, window: Mounted) -> bool {
        self.ui
            .get::<FloatingWindow>(window.frame)
            .is_some_and(FloatingWindow::is_open)
    }

    /// The frame of the open window in front of all others.
    #[cfg(test)]
    pub(super) fn windows_front(&self) -> Option<WidgetId> {
        self.windows.top(&self.ui)
    }

    /// The window or dialog in front of all others: the modal root with the highest z.
    pub(super) fn floating_front(&self) -> Option<WidgetId> {
        self.ui
            .roots()
            .iter()
            .copied()
            .filter(|&id| self.ui.is_modal(id) && self.ui.is_visible(id))
            .max_by_key(|&id| self.ui.z(id))
    }

    /// Who `Escape` belongs to while something floats. A window takes the key itself, so nothing
    /// else may act on it; a picker closes itself and leaves the key alone here. `None` leaves it
    /// to the usual chain.
    pub(super) fn escape_front_window(&self) -> Option<bool> {
        let front = self.floating_front()?;
        if self.ui.z(front) == Some(PICKER_Z) {
            return Some(false);
        }
        self.windows.windows().contains(&front).then_some(true)
    }

    /// Hides the windows that have finished leaving. Once a frame.
    pub(super) fn windows_update(&mut self) {
        if !self.windows.is_empty() {
            self.windows.update(&mut self.ui);
        }
    }
}

#[cfg(test)]
mod tests {
    use horizon_core::Rect;
    use horizon_input::{InputEvent, InputState, Key, MouseButton, Phase, Pointer};

    use crate::HexApp;
    use crate::app::args::LaunchOptions;

    const VIEW: Rect = Rect::new(0.0, 0.0, 1440.0, 900.0);

    /// Runs `input` and then enough frames for a window to finish arriving or leaving.
    fn settle(app: &mut HexApp, input: InputState) {
        app.ui.update(&input, VIEW, 1.0 / 60.0);
        for _ in 0..30 {
            app.ui.update(&InputState::default(), VIEW, 1.0 / 60.0);
            app.windows_update();
        }
    }

    fn escape() -> InputState {
        let mut input = InputState::default();
        input.push(InputEvent::Key {
            key: Key::Escape,
            down: true,
            repeat: false,
        });
        input
    }

    #[test]
    fn each_window_opens_modal_in_front_and_escape_closes_only_the_front_one() {
        let mut app = HexApp::new(LaunchOptions::default());
        app.help_run_command("help.about");
        let about = app.windows_front().expect("About is open");
        app.help_run_command("help.hidl");
        let reference = app.windows_front().expect("the reference is open");
        assert_ne!(about, reference);
        assert!(app.ui.z(reference) > app.ui.z(about));
        assert_eq!(app.floating_front(), Some(reference));
        assert!(app.ui.z(reference) < Some(app.popup_next_z()));
        settle(&mut app, InputState::default());

        assert_eq!(app.escape_front_window(), Some(true));
        settle(&mut app, escape());
        assert_eq!(app.windows_front(), Some(about));
        assert_eq!(app.floating_front(), Some(about));

        settle(&mut app, escape());
        assert_eq!(app.windows_front(), None);
        assert_eq!(app.floating_front(), None);
        assert_eq!(app.escape_front_window(), None);
    }

    #[test]
    fn a_window_blocks_clicks_on_what_is_behind_it() {
        let mut app = HexApp::new(LaunchOptions::default());
        settle(&mut app, InputState::default());
        let corner = glam::vec2(8.0, 120.0);
        let behind = app.ui.hit_test(corner);
        app.help_run_command("help.about");
        settle(&mut app, InputState::default());
        let front = app.windows_front().expect("About is open");
        assert_eq!(app.ui.hit_test(corner), Some(front));
        assert_ne!(app.ui.hit_test(corner), behind);

        // A press on the scrim closes a window that only shows something, and goes no further.
        let mut press = InputState::default();
        press.push(InputEvent::Pointer(Pointer::mouse(
            Phase::Down,
            corner,
            MouseButton::Left,
        )));
        settle(&mut app, press);
        assert_eq!(app.windows_front(), None);
    }
}
