//! Host glue for `NewHidlProjectWindow` (`hidl.new_project`) and `HidlProjectConfigWindow`
//! (`hidl.project_settings`).
//!
//! ## `app.rs` wiring hooks (1-line each for Slot 1)
//! - `mod hidl_project;`
//! - field on `HexApp`: `hidl_project_state: hidl_project::HidlProjectState,`
//! - extend command list with `HexApp::hidl_project_commands()`
//! - in `run_command`: `if self.hidl_project_run_command(id) { return; }`
//! - per frame in `update`: `self.hidl_project_tick();`

use std::fs;
use std::path::PathBuf;

use horizon_ui::{FloatingWindow, WindowSize};

use super::HexApp;
use super::windows::{Mounted, mount_window};
use crate::bridge::{AppAction, CommandDescriptor};
use crate::hidl_project::{
    ConfigEvent, HidlProjectConfigWindow, HidlProjectManifest, NewHidlProjectWindow, WizardEvent,
    parse_project_hor, scaffold_project, serialize_project_hor,
};

/// Per-instance host state for HIDL project wizard & visual `project.hor` editor.
#[derive(Default)]
pub(in crate::app) struct HidlProjectState {
    wizard: Option<Mounted>,
    config: Option<Mounted>,
    manifest_path: Option<PathBuf>,
}

impl HexApp {
    /// Commands registered for the palette, Welcome page, and File menu.
    pub(super) fn hidl_project_commands() -> Vec<CommandDescriptor> {
        vec![
            CommandDescriptor {
                id: "hidl.new_project",
                label: "HIDL: New Project...",
                category: "HIDL",
                shortcut: "",
                action: AppAction::RunCommand("hidl.new_project".to_owned()),
            },
            CommandDescriptor {
                id: "hidl.project_settings",
                label: "HIDL: Project Configuration...",
                category: "HIDL",
                shortcut: "",
                action: AppAction::RunCommand("hidl.project_settings".to_owned()),
            },
        ]
    }

    pub(in crate::app) fn hidl_project_run_command(&mut self, id: &str) -> bool {
        match id {
            "hidl.new_project" => self.hidl_project_open_wizard(),
            "hidl.project_settings" => self.hidl_project_open_config(),
            _ => return false,
        }
        true
    }

    pub(in crate::app) fn hidl_project_open_wizard(&mut self) {
        let default_parent = self
            .primary_root()
            .and_then(|p| p.parent().map(|d| d.to_string_lossy().into_owned()))
            .unwrap_or_default();
        let window = match self.hidl_project_state.wizard {
            Some(window) => window,
            None => {
                let frame = FloatingWindow::new("New HIDL Project")
                    .with_icon("new_folder")
                    .with_size(WindowSize::Medium)
                    .with_fixed_height(crate::hidl_project::wizard_ui::WIZARD_HEIGHT)
                    .with_body_padding(0.0);
                let wizard = NewHidlProjectWindow::new(default_parent);
                let window = mount_window(&mut self.ui, frame, wizard);
                self.hidl_project_state.wizard = Some(window);
                window
            }
        };
        self.window_show(window);
    }

    pub(in crate::app) fn hidl_project_open_config(&mut self) {
        let root = self.primary_root().unwrap_or_else(|| PathBuf::from("."));
        let path = root.join("project.hor");
        let manifest = fs::read_to_string(&path)
            .map(|src| parse_project_hor(&src))
            .unwrap_or_else(|_| {
                let mut m = HidlProjectManifest::default();
                if let Some(name) = root.file_name().and_then(|n| n.to_str()) {
                    m.name = name.to_owned();
                    m.window.title = name.to_owned();
                }
                m
            });
        self.hidl_project_state.manifest_path = Some(path);
        let title = format!("HIDL Project Configuration — {}", manifest.name);
        let window = match self.hidl_project_state.config {
            Some(window) => {
                if let Some(config) = self.ui.get_mut::<HidlProjectConfigWindow>(window.body) {
                    config.set_manifest(manifest);
                }
                window
            }
            None => {
                let frame = FloatingWindow::new("")
                    .with_icon("settings_gear")
                    .with_size(WindowSize::Large)
                    .with_fixed_height(crate::hidl_project::config_ui::CONFIG_HEIGHT)
                    .with_body_padding(0.0);
                let config = HidlProjectConfigWindow::new(manifest);
                let window = mount_window(&mut self.ui, frame, config);
                self.hidl_project_state.config = Some(window);
                window
            }
        };
        if let Some(frame) = self.ui.get_mut::<FloatingWindow>(window.frame) {
            frame.set_title(title);
        }
        self.window_show(window);
    }

    fn hidl_project_close_wizard(&mut self) {
        if let Some(window) = self.hidl_project_state.wizard {
            self.window_hide(window);
        }
    }

    fn hidl_project_close_config(&mut self) {
        if let Some(window) = self.hidl_project_state.config {
            self.window_hide(window);
        }
    }

    /// Per-frame event pump for both HIDL project windows.
    pub(in crate::app) fn hidl_project_tick(&mut self) {
        if let Some(window) = self.hidl_project_state.wizard
            && self.window_is_open(window)
        {
            let id = window.body;
            let events = self
                .ui
                .get_mut::<NewHidlProjectWindow>(id)
                .map(NewHidlProjectWindow::take_events)
                .unwrap_or_default();
            for ev in events {
                match ev {
                    WizardEvent::Close => self.hidl_project_close_wizard(),
                    WizardEvent::BrowseParent => {
                        self.set_status("Enter or paste a parent directory path.", false);
                    }
                    WizardEvent::Create {
                        template,
                        name,
                        parent_dir,
                        namespace,
                        typing,
                        theme,
                    } => match scaffold_project(
                        template,
                        &parent_dir,
                        &name,
                        &namespace,
                        typing,
                        &theme,
                    ) {
                        Ok((root, entry)) => {
                            self.hidl_project_close_wizard();
                            self.queue.push(AppAction::OpenFolder(root));
                            self.queue.push(AppAction::OpenFile(entry));
                            self.set_status(format!("Created HIDL project '{name}'."), false);
                        }
                        Err(err) => {
                            if let Some(w) = self.ui.get_mut::<NewHidlProjectWindow>(id) {
                                w.error = Some(err);
                            }
                        }
                    },
                }
            }
        }

        if let Some(window) = self.hidl_project_state.config
            && self.window_is_open(window)
        {
            let id = window.body;
            let events = self
                .ui
                .get_mut::<HidlProjectConfigWindow>(id)
                .map(HidlProjectConfigWindow::take_events)
                .unwrap_or_default();
            for ev in events {
                match ev {
                    ConfigEvent::Close => self.hidl_project_close_config(),
                    ConfigEvent::OpenSource => {
                        if let Some(path) = self.hidl_project_state.manifest_path.clone() {
                            self.queue.push(AppAction::OpenFile(path));
                        }
                    }
                    ConfigEvent::Save(manifest) => {
                        if let Some(path) = self.hidl_project_state.manifest_path.clone() {
                            match fs::write(&path, serialize_project_hor(&manifest)) {
                                Ok(()) => {
                                    self.set_status(format!("Saved {}", path.display()), false)
                                }
                                Err(err) => self
                                    .set_status(format!("Failed to save project.hor: {err}"), true),
                            }
                        }
                    }
                }
            }
        }
    }
}
