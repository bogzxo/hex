//! Numbers and colours dragged in the editor reach the running game while they change: the
//! script is hot reloaded from the buffer, and a press on a colour swatch opens a picker that
//! rewrites the literal as one undo step.

use std::path::{Path, PathBuf};

use horizon::input::{InputEvent, InputState, MouseButton};
use horizon::ui::editor::{CodeEditor, HidlSwatch};
use horizon::ui::{FloatingWindow, WindowSize};
use horizon_ui::dialogs::ColorPicker;
use horizon_ui::{Action, WidgetId};

use super::HexApp;
use super::windows::{Mounted, mount_window};

/// What `ColorPicker` sends when `Escape` abandons the pick.
const PICKER_CANCEL: &str = "color_picker.cancel";
const PICKER_HEIGHT: f32 = 460.0;

/// The colour being picked and where it goes.
#[derive(Debug, Default)]
pub(super) struct LiveEditState {
    window: Option<Mounted>,
    swatch: Option<HidlSwatch>,
    path: PathBuf,
}

impl HexApp {
    /// Once a frame. The editor is only asked while the pointer works on it.
    pub(super) fn live_edit_frame(&mut self, input: &InputState) {
        if self.live_edit_state.swatch.is_some()
            && !self
                .live_edit_state
                .window
                .is_some_and(|window| self.window_is_open(window))
        {
            self.live_edit_end();
        }
        let left = input.button(MouseButton::Left);
        // A lost focus ends the drag of a number too, and the button is not said to be let go then.
        let lost = input.events().iter().any(|event| matches!(event.event, InputEvent::Focus(false)));
        if !(left.down || left.pressed || left.released || lost) {
            return;
        }
        let Some(slot) = self.editor_slot else {
            return;
        };
        let Some((scrubbed, swatch)) = self
            .with_center_ui(|ui| {
                ui.get_mut::<CodeEditor>(slot).map(|editor| {
                    (
                        editor.take_scrubbed_number().map(|number| number.done),
                        editor.take_swatch_press(),
                    )
                })
            })
            .flatten()
        else {
            return;
        };
        if let Some(done) = scrubbed {
            // The replay of the run with the new number is asked for once, as the drag ends.
            self.live_edit_reload(done);
        }
        if let Some(swatch) = swatch {
            self.live_edit_pick_colour(swatch);
        }
    }

    fn live_edit_pick_colour(&mut self, swatch: HidlSwatch) {
        let Some(path) = self.editor.active_path().map(Path::to_path_buf) else {
            return;
        };
        self.live_edit_end();
        let [r, g, b, a] = swatch.color;
        let color = horizon_core::Color::rgba(r, g, b, a);
        let mut picker = ColorPicker::new(color);
        picker.original = Some(color);
        // A fresh picker each time, so nothing of the last colour is left in it.
        if let Some(old) = self.live_edit_state.window.take() {
            self.ui.remove(old.frame);
        }
        let frame = FloatingWindow::new("Colour")
            .with_icon("symbol-color")
            .with_size(WindowSize::Small)
            .with_height(PICKER_HEIGHT);
        let window = mount_window(&mut self.ui, frame, picker);
        let slot = self.editor_slot;
        if let Some(slot) = slot {
            self.with_center_ui(|ui| {
                if let Some(editor) = ui.get_mut::<CodeEditor>(slot) {
                    editor.begin_live_edit();
                }
            });
        }
        self.live_edit_state = LiveEditState {
            window: Some(window),
            swatch: Some(swatch),
            path,
        };
        self.window_show(window);
    }

    /// Closes the undo step of the pick, if one is open.
    fn live_edit_end(&mut self) {
        if self.live_edit_state.swatch.take().is_none() {
            return;
        }
        if let Some(slot) = self.editor_slot {
            self.with_center_ui(|ui| {
                if let Some(editor) = ui.get_mut::<CodeEditor>(slot) {
                    editor.end_live_edit();
                }
            });
        }
    }

    /// The picker's actions. Returns `true` when the action was its.
    pub(super) fn live_edit_handle_ui_action(&mut self, widget: WidgetId, action: &Action) -> bool {
        let Some(window) = self.live_edit_state.window else {
            return false;
        };
        if widget != window.body {
            return false;
        }
        let color = match action {
            Action::Changed => self
                .ui
                .get::<ColorPicker>(window.body)
                .map(ColorPicker::color),
            Action::Custom(name) if name == PICKER_CANCEL => {
                self.window_hide(window);
                self.ui
                    .get::<ColorPicker>(window.body)
                    .and_then(|picker| picker.original)
            }
            _ => return false,
        };
        let same_file = self.editor.active_path() == Some(self.live_edit_state.path.as_path());
        if let (true, Some(color), Some(mut swatch), Some(slot)) = (
            same_file,
            color,
            self.live_edit_state.swatch,
            self.editor_slot,
        ) {
            let replaced = self
                .with_center_ui(|ui| {
                    ui.get_mut::<CodeEditor>(slot)
                        .is_some_and(|editor| editor.replace_swatch_color_live(&mut swatch, color))
                })
                .unwrap_or(false);
            if replaced {
                self.live_edit_state.swatch = Some(swatch);
                self.live_edit_reload(false);
            }
        }
        true
    }

    /// Hands the active script, as it is in the buffer, to the running game.
    fn live_edit_reload(&mut self, replay: bool) {
        let (Some(slot), Some(path)) = (self.editor_slot, self.editor.active_path()) else {
            return;
        };
        let Some(name) = self.engine_script_name(path) else {
            return;
        };
        let path = path.to_path_buf();
        let Some(text) = self
            .read_center_ui(|ui| {
                ui.get::<CodeEditor>(slot)
                    .map(|editor| editor.document().text())
            })
            .flatten()
        else {
            return;
        };
        self.engine_reload_script(&name, &text, replay);
        self.tools_state.extras.game_heat.reloaded(&path, &text);
    }
}
