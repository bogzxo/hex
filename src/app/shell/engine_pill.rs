//! The way of the Engine workspace out of the window and back: the button beside "Engine" in the title bar, its menu, and
//! dragging it out.

use glam::{Vec2, vec2};
use horizon_core::Origin;
use horizon_input::{InputEvent, InputState, MouseButton, Phase};
use horizon_layout::Style;
use horizon_ui::menus::MenuEntries;
use horizon_ui::{Action, WidgetId};

use super::modes::{PILL_Z, WorkspaceMode};
use crate::app::HexApp;
use crate::app::commands::shortcut_for_command_id;
use crate::bridge::AppAction;
use horizon_ui::look::parts::Variant;
use horizon_ui::controls::Button;
use horizon_ui::look::{Icon, height, space};
use crate::settings::keys_shown;

/// Narrower than a button that stands alone, since it belongs to Engine.
pub(super) const WIDTH: f32 = height::BUTTON - space::TIGHT;
const OUT: &str = "engine.pop_out";
const TO_FRONT: &str = "engine.window_to_front";
const TO_DISPLAY: &str = "engine.window_to_display:";
/// So far the pointer moves before a press is a drag, and so far beyond the edge the window is left.
const DRAGS_FROM: f32 = 6.0;
const LEAVES_FROM: f32 = 8.0;

#[derive(Default)]
pub(super) struct EnginePill {
    button: Option<WidgetId>,
    /// Where Engine was pressed, and whether it is being dragged.
    drag: Option<(Vec2, bool)>,
}

/// Every place the workspace can go to from here, as the menu shows it. `None` is a line between two groups.
fn entries(is_out: bool, displays: &[(usize, bool)]) -> Vec<Option<(String, String)>> {
    let mut entries = if is_out {
        vec![Some(("Bring to Front".to_owned(), TO_FRONT.to_owned())), Some(("Dock in This Window".to_owned(), OUT.to_owned()))]
    } else {
        vec![Some(("Open in Separate Window".to_owned(), OUT.to_owned()))]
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
    pub(super) fn shell_place_engine_pill(&mut self, engine: WidgetId, from_right: f32, y: f32) {
        let is_out = self.engine_state.out.is_some();
        let button = match self.shell_state.engine_pill.button {
            Some(button) => button,
            None => {
                let button = self.ui.add(Button::icon_tool(Icon::OWN_WINDOW));
                self.ui.set_z(button, PILL_Z);
                self.shell_state.engine_pill.button = Some(button);
                button
            }
        };
        self.ui.set_visible(button, true);
        self.ui.set_style(
            button,
            Style {
                anchor: Origin::TopRight,
                pivot: Some(Origin::TopRight),
                position: vec2(-from_right, y),
                size: vec2(WIDTH, height::BUTTON),
                ..Style::default()
            },
        );
        let keys = shortcut_for_command_id(OUT, &self.keybindings.borrow()).map(|keys| format!("({})", keys_shown(keys))).unwrap_or_default();
        let (of_engine, of_button) = if is_out {
            ("The Engine workspace is open in a separate window\nClick to bring it to the front".to_owned(), "Bring Window to Front".to_owned())
        } else {
            (WorkspaceMode::Engine.tooltip().to_owned(), format!("Open in Separate Window {keys}"))
        };
        self.ui.set_tooltip(engine, Some(&of_engine));
        self.ui.set_tooltip(button, Some(of_button.trim_end()));
        for (id, usual) in [(engine, Variant::Ghost), (button, Variant::Faint)] {
            if let Some(button) = self.ui.get_mut::<Button>(id) {
                button.set_variant(if is_out { Variant::Lit } else { usual });
            }
        }
    }

    pub(super) fn shell_hide_engine_pill(&mut self) {
        if let Some(button) = self.shell_state.engine_pill.button {
            self.ui.set_visible(button, false);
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
        let keys = self.shell_menu_keys();
        let displays = self.engine_displays();
        let mut menu = MenuEntries::new();
        for entry in entries(self.engine_state.out.is_some(), &displays) {
            let Some((label, command)) = entry else {
                menu.add_separator();
                continue;
            };
            let action = AppAction::RunCommand(command);
            let keys = keys(&action).unwrap_or_default();
            menu.add(label, action).shortcut = keys;
        }
        self.shell_open_menu_at(at, menu);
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
                        self.set_status("Release outside of the window to open the Engine workspace there", false);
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
    use std::fs;

    use horizon::GameEngine;
    use horizon_input::{InputEvent, MouseButton, Phase, Pointer};

    use super::{WorkspaceMode, entries};
    use crate::app::shortcut_tests::{TEXT, app};
    use crate::app::typing_tests::Window;
    use crate::{HexApp, LaunchOptions};

    /// Once over the start page and once over a file.
    #[test]
    fn a_click_within_one_frame_opens_the_engine() {
        let folder = std::env::temp_dir().join(format!("hex-quick-click-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        let project = folder.join("project");
        fs::create_dir_all(&project).expect("a temporary folder");
        let file = project.join("main.rs");
        fs::write(&file, TEXT).expect("a file");
        let mut hex = HexApp::new(LaunchOptions::default());
        hex.test_data_dir = Some(folder.join("data"));
        let mut window = Window(GameEngine::new(Default::default()));
        window.0.set_scene(hex);
        window.frame();
        app(&mut window).open_folder(project);
        for over in ["the start page", "a file"] {
            if over == "a file" {
                app(&mut window).engine_leave();
                app(&mut window).open_file_at(file.clone(), None, None);
            }
            window.comes_to_rest();
            let hex = app(&mut window);
            assert!(!hex.engine_active(), "{over}");
            let tab = hex.shell_mode_pill(WorkspaceMode::Engine).expect("the tab");
            let at = hex.ui.bounds(tab).expect("its place").center();
            assert_eq!(hex.ui.hit_test(at), Some(tab), "{over}");
            for phase in [Phase::Move, Phase::Down, Phase::Up] {
                window.0.push_input(InputEvent::Pointer(Pointer::mouse(phase, at, MouseButton::Left)));
            }
            window.frame();
            assert!(app(&mut window).engine_active(), "over {over}");
            window.comes_to_rest();
            assert!(app(&mut window).engine_active(), "it stays open over {over}");
        }
        drop(window);
        let _ = fs::remove_dir_all(folder);
    }

    #[test]
    fn the_menu_names_the_displays_that_dont_have_the_window() {
        let labels = |is_out, displays: &[(usize, bool)]| {
            entries(is_out, displays).into_iter().map(|entry| entry.map_or("-".to_owned(), |(label, _)| label)).collect::<Vec<_>>()
        };
        assert_eq!(labels(false, &[(1, true)]), ["Open in Separate Window"]);
        assert_eq!(labels(true, &[(1, false), (2, true)]), ["Bring to Front", "Dock in This Window", "-", "Move to Display 1"]);
        assert_eq!(labels(false, &[(1, true), (2, false)]), ["Open in Separate Window", "-", "Open on Display 2"]);
    }
}
