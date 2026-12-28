//! The card with a kind of marker, beside the list of the markers in the Engine workspace. It stays open while somebody works in the
//! scene, and goes along when the workspace gets a window of its own.

use horizon::prelude::*;
use horizon_layout::{Fill, Style};
use horizon_ui::look::space;
use horizon_ui::{Action, FloatingCard, WidgetId};

use super::HexApp;
use super::engine_mode::window::{engine_ui, workspace, workspace_mut};
use crate::engine::marker_kinds::{KindCard, KindView, Wants};

/// Over the other cards, below the dialogs.
const CARD_Z: i32 = super::dawn_extras::NOTE_Z + 1;
/// It keeps its size while parts of it open, so that nothing goes away from under the pointer.
const SIZE: Vec2 = Vec2::new(388.0, 580.0);

#[derive(Clone, Copy, Debug)]
pub(super) struct OpenKind {
    card: WidgetId,
    view: WidgetId,
    /// What it stands beside.
    about: Option<Rect>,
    /// The room it was placed in.
    room: Rect,
}

impl HexApp {
    /// Every frame of the window that has the Engine workspace: opens the card that it asked for, and does what somebody wants of the
    /// one that is open.
    pub(super) fn engine_kind_tick(&mut self) {
        if self.engine_state.out.is_none() && !self.engine_active() {
            return;
        }
        let Some(view) = workspace!(self) else { return };
        let (is_wanted, goes_on) = (view.wants_kind_card(), view.has_kind());
        if is_wanted {
            self.engine_kind_open();
        } else if !goes_on {
            self.engine_kind_remove();
        }
        let Some(open) = self.engine_state.kind else { return };
        let ui = engine_ui!(self);
        if ui.viewport() != open.room {
            self.engine_kind_place();
        }
        let ui = engine_ui!(self);
        if ui.get::<KindView>(open.view).is_some_and(|view| view.has_wants()) {
            let wants = ui.get_mut::<KindView>(open.view).map(|view| view.take_wants()).unwrap_or_default();
            wants.into_iter().for_each(|wants| self.engine_kind_does(wants));
        }
    }

    fn engine_kind_open(&mut self) {
        if let Some(open) = self.engine_state.kind
            && engine_ui!(ref self).get::<KindView>(open.view).is_some_and(|view| view.is_changed())
        {
            // The other one waits, as nobody said yet what becomes of this one.
            if let Some(view) = workspace_mut!(self) {
                view.take_kind_card();
            }
            let ui = engine_ui!(self);
            if let Some(view) = ui.get_mut::<KindView>(open.view) {
                view.refuse("Save this kind or cancel it before you open another one.".to_owned());
            }
            ui.set_focus(Some(open.view));
            ui.request_redraw();
            return;
        }
        self.engine_kind_remove();
        let Some((model, about)) = workspace_mut!(self).and_then(|view| view.take_kind_card()) else { return };
        let ui = engine_ui!(self);
        let card = ui.add(FloatingCard::new(model.title()));
        ui.set_z(card, CARD_Z);
        let view = ui.add_child(card, KindView::of(model));
        let corner = Style { anchor: Origin::TopLeft, pivot: Some(Origin::TopLeft), ..Style::default() };
        ui.set_style(view, Style { fill: Fill::Both, ..corner });
        ui.set_focus(Some(view));
        self.engine_state.kind = Some(OpenKind { card, view, about, room: Rect::ZERO });
        self.engine_kind_place();
    }

    fn engine_kind_place(&mut self) {
        let Some(open) = &mut self.engine_state.kind else { return };
        let ui = match &mut self.engine_state.out {
            Some(out) => &mut out.ui,
            None => &mut self.ui,
        };
        open.room = ui.viewport();
        let room = open.room.expand(-space::INNER);
        let size = SIZE.min(room.size());
        // Without a place that it is about it is at the right, where it covers the least of the scene.
        let about = open.about.unwrap_or(Rect::new(room.right() + space::GAP, room.y, 0.0, 0.0));
        let place = FloatingCard::beside(about, size, room);
        let corner = Style { anchor: Origin::TopLeft, pivot: Some(Origin::TopLeft), ..Style::default() };
        ui.set_style(open.card, Style { position: place.min(), size: place.size(), ..corner });
        if let Some(card) = ui.get_mut::<FloatingCard>(open.card) {
            card.between = [size; 2];
        }
        ui.request_redraw();
    }

    /// Takes the kind out of the card for a moment, as it and the workspace are asked together.
    fn engine_kind_take(&mut self, open: OpenKind) -> Option<KindCard> {
        engine_ui!(self).get_mut::<KindView>(open.view).map(|view| std::mem::take(&mut **view))
    }

    fn engine_kind_does(&mut self, wants: Wants) {
        let Some(open) = self.engine_state.kind else { return };
        let Some(mut card) = self.engine_kind_take(open) else { return };
        let Some(view) = workspace_mut!(self) else { return };
        let is_done = match wants {
            Wants::Close => {
                view.end_kind();
                true
            }
            Wants::Write => match view.write_kind(&mut card) {
                Ok(()) => true,
                Err(why) => {
                    card.refuse(why);
                    false
                }
            },
            Wants::Remove(at) => {
                match view.why_value_stays(&card, at) {
                    Some(why) => card.refuse(why),
                    None => card.remove(at),
                }
                false
            }
        };
        if is_done {
            self.engine_kind_remove();
            self.engine_take_keyboard();
        } else if let Some(view) = engine_ui!(self).get_mut::<KindView>(open.view) {
            **view = card;
        }
        engine_ui!(self).request_redraw();
    }

    /// Returns whether it was the card's.
    pub(super) fn engine_kind_action(&mut self, widget: WidgetId, action: &Action) -> bool {
        let Some(open) = self.engine_state.kind else { return false };
        if widget == open.card && matches!(action, Action::Custom(name) if name == FloatingCard::CLOSED) {
            self.engine_kind_does(Wants::Close);
            return true;
        }
        widget == open.card || widget == open.view
    }

    fn engine_kind_remove(&mut self) {
        if let Some(open) = self.engine_state.kind.take() {
            engine_ui!(self).remove(open.card);
            engine_ui!(self).request_redraw();
        }
    }

    /// Before the workspace goes out of sight or into another window. The card opens again with it, with all that is in it.
    pub(super) fn engine_kind_put_back(&mut self) {
        let Some(open) = self.engine_state.kind else { return };
        let card = self.engine_kind_take(open);
        self.engine_kind_remove();
        if let (Some(mut card), Some(view)) = (card, workspace_mut!(self)) {
            card.begin();
            view.keep_kind_card(card);
        }
    }

    #[cfg(test)]
    pub(super) fn engine_kind_card(&self) -> Option<(Rect, &KindView)> {
        let open = self.engine_state.kind?;
        let ui = engine_ui!(ref self);
        ui.bounds(open.card).zip(ui.get::<KindView>(open.view))
    }
}

#[cfg(test)]
mod tests {
    use horizon_input::Key;
    use horizon_ui::view::Spot;

    use super::*;
    use crate::app::shortcut_tests::{app, with_a_file};
    use crate::app::typing_tests::Window;
    use crate::engine::EngineWorkspaceView;

    const SCENE: &str = "scene 3d\n\nentity Post {\n    Transform3D { position: (1, 0, 2) },\n}\n";

    fn is_open(window: &mut Window) -> bool {
        app(window).engine_kind_card().is_some()
    }

    #[test]
    fn a_kind_is_added_in_a_card_that_stays_open_beside_the_scene() {
        let (mut window, folder) = with_a_file("kind-card");
        let root = folder.join("project");
        std::fs::create_dir_all(root.join("scenes")).expect("a folder");
        std::fs::write(root.join("project.hor"), "project {\n    name: \"Yard\",\n    entry: \"scenes/Main.scene.hor\",\n}\n").expect("a project");
        std::fs::write(root.join("scenes/Main.scene.hor"), SCENE).expect("a scene");
        app(&mut window).engine_enter();
        window.comes_to_rest();
        let ask = |window: &mut Window| {
            let hex = app(window);
            workspace_mut!(hex).map(EngineWorkspaceView::new_kind).expect("the workspace is there");
            window.comes_to_rest();
        };
        ask(&mut window);
        let (card, view) = app(&mut window).engine_kind_card().expect("the card is open");
        assert!(card.width > 300.0 && card.height > 300.0, "{card:?}");
        assert_eq!(view.spot(), Some(Spot::Own("page")), "the name has the keyboard");
        window.types("gate");
        window.frame();
        // Another one doesn't throw away what is in this one, and neither does a look at the code.
        ask(&mut window);
        app(&mut window).engine_leave();
        window.frame();
        assert!(!is_open(&mut window));
        app(&mut window).engine_enter();
        window.comes_to_rest();
        assert!(is_open(&mut window));
        window.key(Key::Enter, None);
        window.comes_to_rest();
        assert!(!is_open(&mut window), "it is written");
        let hex = app(&mut window);
        workspace_mut!(hex).map(EngineWorkspaceView::finish_saves);
        let text = std::fs::read_to_string(root.join("scripts/Markers.hor")).expect("the script");
        assert!(text.contains("component Gate {"), "{text}");

        // Escape leaves everything as it was.
        ask(&mut window);
        window.types("other");
        window.key(Key::Escape, None);
        window.comes_to_rest();
        assert!(!is_open(&mut window));
        assert_eq!(std::fs::read_to_string(root.join("scripts/Markers.hor")).expect("the script"), text);
        drop(window);
        let _ = std::fs::remove_dir_all(folder);
    }
}
