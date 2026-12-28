//! The card with the colors of a value, beside a field of the Inspector or a color in code. What has the value shows each change at once.
//! `Esc` gives it back what it had, `Enter` or a press beside the card keeps what was chosen.

use horizon::prelude::*;
use horizon_core::Insets;
use horizon_layout::{Fill, Style};
use horizon_ui::dialogs::ColorPicker;
use horizon_ui::look::space;
use horizon_ui::{Action, FloatingCard, Ui, Widget as _, WidgetId};

use super::HexApp;
use super::engine_mode::window::{engine_ui, workspace, workspace_mut};

/// Over the other cards, below the dialogs.
const CARD_Z: i32 = super::dawn_extras::NOTE_Z + 1;
/// Between the colors and the edge of the card, beside what the card leaves free itself.
const AROUND: f32 = space::INNER;

#[derive(Clone, Copy, Debug)]
pub(super) struct ColorCard {
    card: WidgetId,
    picker: WidgetId,
}

/// What somebody did in the card.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Heard {
    Changed(Color),
    Kept,
    TakenBack,
}

impl ColorCard {
    /// Opens it beside `field`, with the keyboard in it.
    pub(super) fn open(ui: &mut Ui, mut picker: ColorPicker, field: Rect) -> Self {
        picker.starts_over = true;
        let size = picker.measure(&ui.font, Vec2::INFINITY) + FloatingCard::AROUND + vec2(AROUND * 2.0, AROUND);
        let place = FloatingCard::beside(field, size, ui.viewport().expand(-space::INNER));
        let card = ui.add(FloatingCard::new("Color").sized_between(size, size));
        ui.set_z(card, CARD_Z);
        let corner = Style { anchor: Origin::TopLeft, pivot: Some(Origin::TopLeft), ..Style::default() };
        ui.set_style(card, Style { position: place.min(), size: place.size(), ..corner });
        let picker = ui.add_child(card, picker);
        ui.set_style(picker, Style { fill: Fill::Both, margin: Insets::new(AROUND, 0.0, AROUND, AROUND), ..corner });
        ui.set_focus(Some(picker));
        ui.request_redraw();
        Self { card, picker }
    }

    pub(super) fn close(self, ui: &mut Ui) {
        ui.remove(self.card);
        ui.request_redraw();
    }

    #[cfg(test)]
    pub(super) fn place(self, ui: &Ui) -> Option<Rect> {
        ui.bounds(self.card)
    }

    /// Whether somebody went on to something else.
    pub(super) fn is_left(self, ui: &Ui) -> bool {
        ui.focused() != Some(self.picker)
    }

    pub(super) fn heard(self, ui: &Ui, widget: WidgetId, action: &Action) -> Option<Heard> {
        match action {
            Action::Custom(name) if widget == self.card && name == FloatingCard::CLOSED => Some(Heard::Kept),
            _ if widget != self.picker => None,
            Action::Changed => ui.get::<ColorPicker>(self.picker).map(|picker| Heard::Changed(picker.color())),
            Action::Submitted(_) => Some(Heard::Kept),
            Action::Custom(name) if name == ColorPicker::CANCELLED => Some(Heard::TakenBack),
            _ => None,
        }
    }
}

impl HexApp {
    /// Every frame of the window that has the Engine workspace: opens the card that its Inspector asked for, and puts it away once
    /// somebody is done with it.
    pub(super) fn engine_color_tick(&mut self) {
        let Some(view) = workspace!(self) else { return };
        let (is_wanted, goes_on) = (view.wants_color_card(), view.is_picking());
        let open = self.engine_state.color;
        let is_left = open.is_some_and(|card| card.is_left(engine_ui!(ref self)));
        if !is_wanted && (open.is_none() || goes_on && !is_left) {
            return;
        }
        if let Some(card) = self.engine_state.color.take() {
            card.close(engine_ui!(self));
        }
        let Some(view) = workspace_mut!(self) else { return };
        match view.take_color_card() {
            Some((picker, field)) => self.engine_state.color = Some(ColorCard::open(engine_ui!(self), picker, field)),
            None => view.end_pick(true),
        }
    }

    /// What somebody did in the card is done to the field. Returns whether it was the card's.
    pub(super) fn engine_color_action(&mut self, widget: WidgetId, action: &Action) -> bool {
        let Some(card) = self.engine_state.color else { return false };
        let Some(heard) = card.heard(engine_ui!(ref self), widget, action) else { return false };
        let Some(view) = workspace_mut!(self) else { return false };
        match heard {
            Heard::Changed(color) => view.pick(color),
            Heard::Kept => view.end_pick(true),
            Heard::TakenBack => view.end_pick(false),
        }
        if !matches!(heard, Heard::Changed(_)) {
            self.engine_color_close();
            self.engine_take_keyboard();
        }
        engine_ui!(self).request_redraw();
        true
    }

    /// Before the workspace goes to another window. What was chosen stays.
    pub(super) fn engine_color_close(&mut self) {
        let Some(card) = self.engine_state.color.take() else { return };
        card.close(engine_ui!(self));
        if let Some(view) = workspace_mut!(self) {
            view.end_pick(true);
        }
    }
}

#[cfg(test)]
mod tests {
    use horizon_input::{Key, MouseButton, Phase};
    use horizon_ui::editor::CodeEditor;

    use super::*;
    use crate::app::pointer_tests::{place, pointer};
    use crate::app::shortcut_tests::{app, with_a_file};
    use crate::app::typing_tests::Window;

    const CODE: &str = "behaviour Dune() {\n    let sand = vec(1.00, 0.5, 0.25);\n}\n";

    fn click(window: &mut Window, at: Vec2) {
        pointer(window, Phase::Down, at, MouseButton::Left);
        pointer(window, Phase::Up, at, MouseButton::Left);
        window.frame();
    }

    /// Hex with a color in its code, and the card open beside it.
    fn with_the_card(name: &str) -> (Window, std::path::PathBuf, Rect) {
        let (mut window, folder) = with_a_file(name);
        let file = folder.join("project/Dune.hor");
        std::fs::write(&file, CODE).expect("a script");
        app(&mut window).open_file_at(file, None, None);
        window.comes_to_rest();
        let swatch = app(&mut window).with_mounted_editor(|code: &mut CodeEditor| {
            assert_eq!(code.swatches().len(), 1);
            code.swatch_bounds(0)
        });
        let swatch = swatch.flatten().expect("a swatch behind the line");
        click(&mut window, swatch.center());
        let card = app(&mut window).live_edit_card().expect("the card is open");
        assert!(card.x > swatch.right(), "it doesn't cover the color it is about");
        (window, folder, card)
    }

    #[test]
    fn a_color_in_code_changes_at_once_and_escape_brings_it_back() {
        let (mut window, folder, card) = with_the_card("color-back");
        // The upper left of the field is white.
        click(&mut window, card.min() + vec2(16.0, FloatingCard::AROUND.y + 2.0));
        assert!(!window.text().contains("vec(1.00, 0.5, 0.25)"), "{}", window.text());
        window.key(Key::Escape, None);
        window.frame();
        assert_eq!(app(&mut window).live_edit_card(), None);
        assert_eq!(window.text(), CODE);
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn a_press_beside_the_card_keeps_the_color() {
        let (mut window, folder, card) = with_the_card("color-kept");
        click(&mut window, card.min() + vec2(16.0, FloatingCard::AROUND.y + 2.0));
        let chosen = window.text();
        assert_ne!(chosen, CODE);
        let code = place(&mut window, 0, 3);
        assert!(!card.contains(code));
        click(&mut window, code);
        assert_eq!(app(&mut window).live_edit_card(), None);
        assert_eq!(window.text(), chosen);
        app(&mut window).with_mounted_editor(|code: &mut CodeEditor| code.document_mut().undo());
        assert_eq!(window.text(), CODE, "all of it is one step");
        let _ = std::fs::remove_dir_all(folder);
    }
}
