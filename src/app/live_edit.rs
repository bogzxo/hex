//! Numbers and colours dragged in the editor reach the running game while they change: the
//! script is hot reloaded from the buffer. A press on a colour swatch opens the card with the colours beside it, and all that is
//! chosen there is one undo step.

use std::path::PathBuf;

use horizon::input::{InputEvent, InputState, MouseButton};
use horizon::ui::editor::{CodeEditor, HidlSwatch, SwatchPick};
use horizon_core::Color;
use horizon_ui::dialogs::ColorPicker;
use horizon_ui::{Action, WidgetId};

use super::HexApp;
use super::color_card::{ColorCard, Heard};

/// The colour being picked and where it goes.
#[derive(Debug, Default)]
pub(super) struct LiveEditState {
    open: Option<(ColorCard, SwatchPick, PathBuf)>,
}

impl HexApp {
    /// Once a frame. The editor is only asked while the pointer works on it.
    pub(super) fn live_edit_frame(&mut self, input: &InputState) {
        let is_done = self.live_edit_state.open.as_ref().is_some_and(|(card, _, path)| {
            card.is_left(&self.ui) || self.editor.active_path() != Some(path.as_path())
        });
        if is_done {
            self.live_edit_close();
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
        let (Some(slot), Some(path)) = (self.editor_slot, self.editor.active_path().map(ToOwned::to_owned)) else {
            return;
        };
        self.live_edit_close();
        let color = |[r, g, b, a]: [f32; 4]| Color::rgba(r, g, b, a);
        let found = self.read_center_ui(|ui| {
            let editor = ui.get::<CodeEditor>(slot)?;
            let pick = editor.begin_pick(swatch)?;
            let swatches = editor.swatches();
            let at = swatches.iter().position(|one| (one.line, one.column) == (swatch.line, swatch.column))?;
            let there = ColorPicker::most_used(swatches.iter().map(|one| color(one.color)));
            Some((pick, there, editor.swatch_bounds(at)?))
        });
        let Some((pick, there, place)) = found.flatten() else { return };
        let was = color(swatch.color);
        let picker = ColorPicker::new(was).with_original(Some(was)).with_alpha(pick.takes_opacity()).with_swatches("In this file", there);
        let card = ColorCard::open(&mut self.ui, picker, place);
        self.live_edit_state.open = Some((card, pick, path));
    }

    /// Puts the card away. What was chosen stays.
    fn live_edit_close(&mut self) {
        if let Some((card, ..)) = self.live_edit_state.open.take() {
            card.close(&mut self.ui);
        }
    }

    /// What somebody did in the card. Returns `true` when it was the card's.
    pub(super) fn live_edit_handle_ui_action(&mut self, widget: WidgetId, action: &Action) -> bool {
        let Some((card, mut pick, path)) = self.live_edit_state.open.clone() else {
            return false;
        };
        let Some(heard) = card.heard(&self.ui, widget, action) else {
            return false;
        };
        let slot = self.editor_slot.filter(|_| self.editor.active_path() == Some(path.as_path()));
        if let Some(slot) = slot.filter(|_| heard != Heard::Kept) {
            self.with_center_ui(|ui| {
                let Some(editor) = ui.get_mut::<CodeEditor>(slot) else { return };
                match heard {
                    Heard::Changed(color) => {
                        editor.write_pick(&mut pick, color);
                    }
                    _ => editor.take_pick_back(&pick),
                }
            });
            self.live_edit_reload(false);
        }
        if matches!(heard, Heard::Changed(_)) {
            self.live_edit_state.open = Some((card, pick, path));
        } else {
            self.live_edit_close();
            self.focus_editor_slot();
        }
        true
    }

    /// Where the card with the colours is, while it is open.
    #[cfg(test)]
    pub(super) fn live_edit_card(&self) -> Option<horizon_core::Rect> {
        self.live_edit_state.open.as_ref().and_then(|(card, ..)| card.place(&self.ui))
    }

    /// Hands the active script, as it is in the buffer, to the running game.
    fn live_edit_reload(&mut self, replay: bool) {
        let (Some(slot), Some(path)) = (self.editor_slot, self.editor.active_path()) else {
            return;
        };
        let Some(name) = self.engine_script_name(path) else {
            return;
        };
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
    }
}
