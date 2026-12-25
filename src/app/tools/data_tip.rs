//! While a program is stopped, resting the mouse on a value shows what it is, and what is in it.

use std::path::Path;

use horizon::ui::editor_services::TextRange;
use horizon_core::Rect;

use crate::app::HexApp;
use crate::tools::data_tip::{DataTip, TipAction, looked_expression};
use crate::tools::debug::LookAnswer;

/// What the card has to say about the word under the mouse.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::app) enum TipState {
    /// The debugger doesn't know the word, or there is no program that is stopped.
    Nothing,
    Asked,
    Shown,
    /// It was shown, and the program went on.
    Over,
}

impl HexApp {
    /// Asks the debugger about the word from `start` to `end` of `line`, when it is stopped in this file.
    pub(in crate::app) fn data_tip_ask(&mut self, path: &Path, line: &str, start: usize, end: usize) {
        self.tools.debug.end_look();
        if self.tools.debug.is_stopped_in(path)
            && let Some(expression) = looked_expression(line, start, end)
        {
            self.tools.debug.look_at(expression);
        }
    }

    /// Shows or updates the card for the word at `range`.
    pub(in crate::app) fn data_tip_sync(&mut self, range: TextRange) -> TipState {
        let Some(id) = self.tools_state.panel_ids.datatip else {
            return TipState::Nothing;
        };
        let open = self.read_center_ui(|ui| ui.is_visible(id)).unwrap_or(false);
        let root = match self.tools.debug.look() {
            // A value that was changed is asked for again, and the card stays meanwhile.
            Some(look) if look.answer == LookAnswer::Asked => {
                return if open { TipState::Shown } else { TipState::Asked };
            }
            Some(look) => match &look.answer {
                LookAnswer::Is(value) => Some((look.expression.clone(), value.clone())),
                _ => None,
            },
            None if open => return TipState::Over,
            None => None,
        };
        let Some((expression, root)) = root else {
            return TipState::Nothing;
        };
        let Some(word) = self.with_mounted_editor(|editor| editor.word_bounds(range)).flatten() else {
            return TipState::Nothing;
        };
        // What is behind a value comes later than the value, so the card would first be small and then grow.
        let waits = root.reference > 0 && !self.tools.debug.is_answered(root.reference);
        if waits && !open {
            return TipState::Asked;
        }
        let (Some(workbench), debug) = (self.workbench_host, &self.tools.debug) else {
            return TipState::Nothing;
        };
        let Some(host) = self.ui.get_mut::<crate::dock::DockWorkbenchHost>(workbench) else {
            return TipState::Nothing;
        };
        let ui = host.ensure_center_ui();
        let changed = ui.get_mut::<DataTip>(id).is_some_and(|tip| tip.show(word, &expression, &root, debug));
        ui.set_visible(id, true);
        if changed {
            ui.request_redraw();
            self.ui.request_redraw();
        }
        TipState::Shown
    }

    /// Where the card is, and whether somebody writes a value in it.
    pub(in crate::app) fn data_tip_card(&self) -> Option<(Rect, bool)> {
        let id = self.tools_state.panel_ids.datatip?;
        let card = |tip: &DataTip| Some((tip.card()?, tip.is_editing()));
        self.read_center_ui(|ui| ui.get::<DataTip>(id).and_then(card)).flatten()
    }

    /// Takes the card away. True when there was one.
    pub(in crate::app) fn data_tip_close(&mut self) -> bool {
        self.tools.debug.end_look();
        let (Some(id), slot) = (self.tools_state.panel_ids.datatip, self.editor_slot) else {
            return false;
        };
        let close = |ui: &mut horizon::ui::Ui| {
            if !ui.is_visible(id) {
                return false;
            }
            if let Some(tip) = ui.get_mut::<DataTip>(id) {
                tip.close();
            }
            // A value was written in it, and now the code has the keyboard again.
            if ui.focused() == Some(id) {
                ui.set_focus(slot);
            }
            ui.set_visible(id, false);
            true
        };
        self.with_center_ui(close).unwrap_or(false)
    }

    /// Does what was pressed in the card.
    pub(in crate::app) fn data_tip_poll(&mut self) {
        let Some(id) = self.tools_state.panel_ids.datatip else {
            return;
        };
        if !self.read_center_ui(|ui| ui.is_visible(id)).unwrap_or(false) {
            return;
        }
        let slot = self.editor_slot;
        let take = |ui: &mut horizon::ui::Ui| {
            let has_keyboard = ui.focused() == Some(id);
            let tip = ui.get_mut::<DataTip>(id)?;
            if tip.is_editing() && !has_keyboard {
                tip.stop_editing();
            }
            let (actions, editing) = (tip.drain_actions(), tip.is_editing());
            if has_keyboard && !editing {
                ui.set_focus(slot);
            }
            Some(actions)
        };
        for action in self.with_center_ui(take).flatten().unwrap_or_default() {
            let debug = &mut self.tools.debug;
            let done = match action {
                TipAction::Toggle(reference) => {
                    debug.toggle_value(reference);
                    Ok(())
                }
                TipAction::Watch(expression) => {
                    if !debug.watches().iter().any(|watch| watch.expression == expression) {
                        debug.add_watch(&expression);
                    }
                    self.set_status(format!("{expression} is in the watches of the debug panel"), false);
                    Ok(())
                }
                TipAction::Why(expression) => debug.ask_why(&expression),
                TipAction::Set { parent, name, value } => debug.set_variable(parent, &name, &value).map(drop),
                TipAction::SetRoot { expression, value } => debug.set_looked(&expression, &value),
            };
            if let Err(why_not) = done {
                self.set_status(why_not, true);
            }
            self.tools_state.debug_panel_dirty = true;
        }
    }
}
