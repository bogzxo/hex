//! The way of the Engine workspace out of the window and back: the button beside "Engine" in the title bar, its menu, and
//! dragging it out.

use std::collections::HashMap;

use glam::{Vec2, vec2};
use horizon_core::{Insets, Origin};
use horizon_input::{InputEvent, InputState, MouseButton, Phase};
use horizon_layout::Style;
use horizon_ui::commands::{MenuItemModel, MenuModel};
use horizon_ui::controls::Button;
use horizon_ui::theme::Tone;
use horizon_ui::{Action, Paint, Widget, WidgetId};

use super::modes::{PILL_H, PILL_Z, WorkspaceMode};
use crate::app::HexApp;
use crate::app::commands::shortcut_for_command_id;
use crate::bridge::AppAction;
use crate::settings::keys_shown;

pub(super) const WIDTH: f32 = 26.0;
const OUT: &str = "engine.pop_out";
const TO_FRONT: &str = "engine.window_to_front";
const TO_DISPLAY: &str = "engine.window_to_display:";
/// So far the pointer moves before a press is a drag, and so far beyond the edge the window is left.
const DRAGS_FROM: f32 = 6.0;
const LEAVES_FROM: f32 = 8.0;

#[derive(Default)]
pub(super) struct EnginePill {
    button: Option<WidgetId>,
    rim: Option<WidgetId>,
    /// Where Engine was pressed, and whether it is being dragged.
    drag: Option<(Vec2, bool)>,
}

/// Around Engine while its workspace has a window of its own.
struct Rim;

impl Widget for Rim {
    fn hit_test_visible(&self) -> bool {
        false
    }

    fn measure(&self, _font: &horizon_graphics::Font, available: Vec2) -> Vec2 {
        available
    }

    fn paint(&self, ctx: &mut Paint<'_>) {
        ctx.canvas.stroke_rect(ctx.bounds, 6.0, 1.0, ctx.theme.accent.with_alpha(0.6));
    }
}

/// Every place the workspace can go to from here, as the menu shows it. `None` is a line between two groups.
fn entries(is_out: bool, displays: &[(usize, bool)]) -> Vec<Option<(String, String)>> {
    let mut entries = if is_out {
        vec![Some(("Bring to the Front".to_owned(), TO_FRONT.to_owned())), Some(("Dock into This Window".to_owned(), OUT.to_owned()))]
    } else {
        vec![Some(("Open in Its Own Window".to_owned(), OUT.to_owned()))]
    };
    if displays.len() > 1 {
        entries.push(None);
        let verb = if is_out { "Move to" } else { "Open on" };
        let free = displays.iter().filter(|(_, has_it)| !has_it);
        entries.extend(free.map(|(number, _)| Some((format!("{verb} Display {number}"), format!("{TO_DISPLAY}{number}")))));
    }
    entries
}

impl HexApp {
    /// Puts the button at the right end of Engine, which ends `from_right` before the right edge of the window.
    pub(super) fn shell_place_engine_pill(&mut self, engine: WidgetId, from_right: f32, width: f32, y: f32) {
        let is_out = self.engine_state.out.is_some();
        let button = match self.shell_state.engine_pill.button {
            Some(button) => button,
            None => {
                let mut button = Button::new("")
                    .with_flat(true)
                    .with_focusable(false)
                    .with_padding(Insets::ZERO)
                    .with_icon_size(15.0)
                    .with_icon("link-external");
                button.set_animated(false);
                let button = self.ui.add(button);
                self.ui.set_z(button, PILL_Z);
                self.shell_state.engine_pill.button = Some(button);
                let rim = self.ui.add(Rim);
                self.ui.set_z(rim, PILL_Z - 1);
                self.shell_state.engine_pill.rim = Some(rim);
                button
            }
        };
        let place = |from_right: f32, width: f32| Style {
            anchor: Origin::TopRight,
            pivot: Some(Origin::TopRight),
            position: vec2(-from_right, y),
            size: vec2(width, PILL_H),
            ..Style::default()
        };
        self.ui.set_visible(button, true);
        self.ui.set_style(button, place(from_right, WIDTH));
        if let Some(rim) = self.shell_state.engine_pill.rim {
            self.ui.set_visible(rim, is_out);
            self.ui.set_style(rim, place(from_right, WIDTH + width));
        }
        let keys = shortcut_for_command_id(OUT, &self.keybindings.borrow()).map(keys_shown).unwrap_or_default();
        let (of_engine, of_button) = if is_out {
            ("The engine workspace is in its own window. Click to bring it to the front".to_owned(), "Bring its window to the front".to_owned())
        } else {
            (WorkspaceMode::Engine.tooltip().to_owned(), format!("Open in its own window {keys}"))
        };
        self.ui.set_tooltip(engine, Some(&of_engine));
        self.ui.set_tooltip(button, Some(of_button.trim_end()));
        for id in [engine, button] {
            if let Some(button) = self.ui.get_mut::<Button>(id).filter(|_| is_out) {
                button.set_tone(Tone::Accent);
            }
        }
        if let Some(button) = self.ui.get_mut::<Button>(button).filter(|_| !is_out) {
            button.set_tone(Tone::Neutral);
        }
    }

    pub(super) fn shell_hide_engine_pill(&mut self) {
        let pill = &self.shell_state.engine_pill;
        for id in [pill.button, pill.rim].into_iter().flatten() {
            self.ui.set_visible(id, false);
        }
    }

    /// `true` when `widget` is the button beside Engine.
    pub(super) fn shell_route_engine_pill(&mut self, widget: WidgetId, action: &Action) -> bool {
        if self.shell_state.engine_pill.button != Some(widget) {
            return false;
        }
        if matches!(action, Action::Pressed) {
            let does = if self.engine_state.out.is_some() { TO_FRONT } else { OUT };
            self.queue.push(AppAction::RunCommand(does.to_owned()));
        }
        true
    }

    /// Whether `at` is on Engine or on the button beside it.
    fn shell_is_on_engine(&self, at: Vec2) -> bool {
        let engine = self.shell_mode_pill(WorkspaceMode::Engine);
        let hit = self.ui.hit_test(at);
        hit.is_some() && (hit == engine || hit == self.shell_state.engine_pill.button)
    }

    /// The menu of a right click on Engine. `false` where Engine isn't.
    pub(super) fn shell_open_engine_menu_at(&mut self, at: Vec2) -> bool {
        if !self.shell_is_on_engine(at) {
            return false;
        }
        let keys = shortcut_for_command_id(OUT, &self.keybindings.borrow()).map(keys_shown).unwrap_or_default();
        let displays = self.engine_displays();
        let mut model = MenuModel::new("Engine");
        let mut actions = HashMap::new();
        for (id, entry) in (1..).zip(entries(self.engine_state.out.is_some(), &displays)) {
            let Some((label, command)) = entry else {
                model.add_separator();
                continue;
            };
            let mut item = MenuItemModel::action(id, label);
            if command == OUT {
                item.shortcut.clone_from(&keys);
            }
            model.add_item(item);
            actions.insert(id, AppAction::RunCommand(command));
        }
        self.shell_open_menu_at(at, model, actions);
        true
    }

    /// Follows a press on Engine. Let go outside of the window, the workspace opens there.
    pub(in crate::app) fn shell_drag_engine_out(&mut self, input: &InputState) {
        for event in input.events() {
            let InputEvent::Pointer(pointer) = &event.event else { continue };
            let at = pointer.position;
            match pointer.phase {
                Phase::Down if pointer.button == MouseButton::Left => {
                    let is_there = self.engine_state.out.is_none() && self.shell_is_on_engine(at);
                    self.shell_state.engine_pill.drag = is_there.then_some((at, false));
                }
                Phase::Move => {
                    if let Some((from, drags)) = &mut self.shell_state.engine_pill.drag
                        && !*drags
                        && from.distance(at) > DRAGS_FROM
                    {
                        *drags = true;
                        self.set_status("Let go outside of the window to open the Engine there", false);
                    }
                }
                Phase::Up | Phase::Cancel => {
                    let Some((_, true)) = self.shell_state.engine_pill.drag.take() else { continue };
                    self.set_status("", false);
                    let window = self.ui.viewport().expand(LEAVES_FROM);
                    if pointer.phase == Phase::Up && !window.contains(at) {
                        self.engine_pop_out_under(at);
                    }
                }
                _ => {}
            }
        }
    }

    /// The commands of the menu that no list names, since they are about one display.
    pub(in crate::app) fn shell_run_engine_window_command(&mut self, id: &str) -> bool {
        if id == TO_FRONT {
            self.engine_window_to_front();
        } else if let Some(number) = id.strip_prefix(TO_DISPLAY).and_then(|number| number.parse().ok()) {
            self.engine_window_to_display(number);
        } else {
            return false;
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::entries;

    #[test]
    fn the_menu_names_the_displays_that_dont_have_the_window() {
        let labels = |is_out, displays: &[(usize, bool)]| {
            entries(is_out, displays).into_iter().map(|entry| entry.map_or("-".to_owned(), |(label, _)| label)).collect::<Vec<_>>()
        };
        assert_eq!(labels(false, &[(1, true)]), ["Open in Its Own Window"]);
        assert_eq!(labels(true, &[(1, false), (2, true)]), ["Bring to the Front", "Dock into This Window", "-", "Move to Display 1"]);
        assert_eq!(labels(false, &[(1, true), (2, false)]), ["Open in Its Own Window", "-", "Open on Display 2"]);
    }
}
