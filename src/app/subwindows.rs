//! The Settings window (`Ctrl+,`), which has the keyboard shortcuts (`Ctrl+K Ctrl+S`) too, and the settings as files. It is
//! mounted on first use and ordered by the window stack (`windows.rs`).

use std::path::Path;
use std::rc::Rc;

use glam::{Vec2, vec2};
use horizon_core::Rect;
use horizon_core::diagnostics::SlowRender;
use horizon_ui::settings::{DiskStorage, SettingsStorage};
use horizon_ui::{FloatingWindow, WidgetId};

use super::HexApp;
use super::windows::{Mounted, mount_window};
use crate::bridge::AppAction;
use crate::settings::{SettingsPanel, SettingsPanelTab, save_to, write_keys_hor};

const SETTINGS_MIN_W: f32 = 640.0;
const SETTINGS_MIN_H: f32 = 420.0;
const SETTINGS_W: f32 = 1220.0;
const SETTINGS_H: f32 = 800.0;

/// What this module holds.
#[derive(Default)]
pub(in crate::app) struct SubwindowsState {
    settings: Option<Mounted>,
}

fn centered_rect(viewport: Vec2, w: f32, h: f32) -> Rect {
    let x = ((viewport.x - w) * 0.5).max(16.0).round();
    let y = ((viewport.y - h) * 0.5).max(40.0).round();
    Rect::new(
        x,
        y,
        w.min(viewport.x - 32.0).max(200.0),
        h.min(viewport.y - 64.0).max(160.0),
    )
}

impl HexApp {
    /// The contents of the Settings window, once it was opened.
    pub(in crate::app) fn settings_window(&mut self) -> Option<&mut SettingsPanel> {
        self.ui.get_mut::<SettingsPanel>(self.subwindows_settings_widget()?)
    }

    pub(in crate::app) fn subwindows_settings_widget(&self) -> Option<WidgetId> {
        self.subwindows_state.settings.map(|window| window.body)
    }

    pub(in crate::app) fn subwindows_settings_is_open(&self) -> bool {
        self.subwindows_state.settings.is_some_and(|window| self.window_is_open(window))
    }

    /// Closes the Settings window. `false` when it isn't open.
    pub(in crate::app) fn subwindows_close_settings(&mut self) -> bool {
        let Some(window) = self.subwindows_state.settings else {
            return false;
        };
        if !self.window_is_open(window) {
            return false;
        }
        self.window_hide(window);
        true
    }

    /// Opens the Settings window at the setting `key`.
    pub(in crate::app) fn subwindows_open_setting(&mut self, key: &str) {
        self.subwindows_open_settings(SettingsPanelTab::Preferences);
        if let Some(panel) = self.settings_window() {
            panel.page_mut().reveal(key);
        }
    }

    /// Opens the Settings window (`Ctrl+,` / gear icon) with one of its pages.
    pub(in crate::app) fn subwindows_open_settings(&mut self, tab: SettingsPanelTab) {
        let window = match self.subwindows_state.settings {
            Some(window) => window,
            None => {
                let _slow = SlowRender::scope("the Settings window", "make");
                let frame = FloatingWindow::new("Settings")
                    .with_resizable(vec2(SETTINGS_MIN_W, SETTINGS_MIN_H))
                    .with_own_head();
                let files = self.session_state.controller.files();
                let (settings, keys) = (Rc::clone(&self.settings), Rc::clone(&self.keybindings));
                let mut panel = SettingsPanel::new(settings, keys, files, self.modules.clone());
                panel.set_system(self.preferences_system());
                panel.show_updates(&self.updates.switches);
                let window = mount_window(&mut self.ui, frame, panel);
                // After the first time it is where the reader left it.
                let place = self.subwindows_place(vec2(SETTINGS_W, SETTINGS_H));
                if let Some(frame) = self.ui.get_mut::<FloatingWindow>(window.frame) {
                    frame.place(place);
                }
                self.subwindows_state.settings = Some(window);
                window
            }
        };
        self.updates_learn_switches();
        if let Some(panel) = self.settings_window() {
            panel.set_tab(tab);
        }
        self.window_show(window);
    }

    /// Where a window of this size opens the first time.
    pub(in crate::app) fn subwindows_place(&self, size: Vec2) -> Rect {
        centered_rect(self.subwindows_viewport(), size.x, size.y)
    }

    fn subwindows_viewport(&self) -> Vec2 {
        if self.last_viewport.x > 0.0 {
            self.last_viewport
        } else {
            vec2(1440.0, 900.0)
        }
    }

    /// Opens the user's settings as text. Without a file there is nothing in it yet that differs from the usual.
    fn subwindows_open_settings_file(&mut self) {
        let Some(path) = self.settings.borrow().file_path().map(Path::to_path_buf) else {
            return;
        };
        if !path.exists() {
            let saved = self.session_state.storage.clone().map(|storage| save_to(storage.as_ref(), &path, &self.settings.borrow()));
            if let Some(Err(error)) = saved {
                self.set_status(format!("Can't open Settings: {error}"), true);
                return;
            }
        }
        self.queue.push(AppAction::OpenFile(path));
    }

    /// Opens the settings of the project as text.
    fn subwindows_open_project_settings_file(&mut self) {
        let Some(path) = self.settings.borrow().workspace_path().map(Path::to_path_buf) else {
            self.set_status("No folder open. Project settings are stored in the project folder.", true);
            return;
        };
        if !path.exists() {
            let empty = "// Settings of this project. They override user settings.\nlet settings = {\n};\n";
            if let Err(error) = DiskStorage.write(&path, empty) {
                self.set_status(format!("Can't open the project settings: {error}"), true);
                return;
            }
        }
        self.queue.push(AppAction::OpenFile(path));
    }

    /// Opens the keyboard shortcuts as text, in a file without any if none was changed yet.
    fn subwindows_open_keys_file(&mut self) {
        let Some(path) = self.session_state.controller.paths().map(|paths| paths.keys_file.clone()) else {
            return;
        };
        if !path.exists() {
            let empty = write_keys_hor(&[]).map_err(|error| error.to_string());
            if let Err(error) = empty.and_then(|text| DiskStorage.write(&path, &text).map_err(|error| error.to_string())) {
                self.set_status(format!("Can't open the keyboard shortcuts: {error}"), true);
                return;
            }
        }
        self.queue.push(AppAction::OpenFile(path));
    }

    /// Handles subwindow commands from menus, palette, or Welcome footer links.
    pub(in crate::app) fn subwindows_run_command(&mut self, id: &str) -> bool {
        match id {
            "settings.open" | "workbench.action.openSettings" => {
                self.subwindows_open_settings(SettingsPanelTab::Preferences);
            }
            "settings.open_file" => self.subwindows_open_settings_file(),
            "settings.open_project_file" => self.subwindows_open_project_settings_file(),
            "settings.take_back" => {
                if let Some(panel) = self.settings_window() {
                    panel.take_back();
                    self.ui.request_redraw();
                }
            }
            "keybindings.open_file" => self.subwindows_open_keys_file(),
            "settings.export" => self.profile_export(),
            "settings.import" => self.profile_import(),
            _ => return self.updates_run_command(id),
        }
        true
    }
}
