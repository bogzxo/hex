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
use std::path::{Path, PathBuf};

use horizon::ui::file_browser::FileDialogRequest;
use horizon::ui::platform::PlatformDialogs;
use horizon_ui::{FloatingWindow, WindowSize};

use super::HexApp;
use super::shell::WorkspaceMode;
use super::windows::{Mounted, mount_window};
use crate::bridge::{AppAction, CommandDescriptor};
use crate::editor::write_atomic;
use crate::script_runs::Place;
use crate::hidl_project::{
    ConfigEvent, HidlProjectConfigWindow, HidlProjectManifest, NewHidlProjectWindow, ProjectTemplate, WizardEvent,
    parse_project_hor, scaffold_project,
};

pub(crate) const GUIDE_3D: &str = include_str!("../../docs/guide/first-3d-game.md");
/// The command that opens the page about extensions.
pub(super) const EXTENSIONS_GUIDE: &str = "help.extensions";
/// The command that opens the change log.
pub(super) const CHANGE_LOG: &str = "help.release_notes";
/// The pages of the Help menu: the command, the name of the page and its text.
const GUIDES: [(&str, &str, &str); 4] = [
    ("help.guide", "Getting Started with HexRS", include_str!("../../docs/guide/hex.md")),
    ("help.first_3d_game", "Your First 3D Game", GUIDE_3D),
    (EXTENSIONS_GUIDE, "Writing an Extension", include_str!("../../../hidl/docs/spec/v1/extensions.md")),
    (CHANGE_LOG, "New in HexRS", include_str!("../../CHANGELOG.md")),
];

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
                label: "New Project...",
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
            CommandDescriptor {
                id: "help.guide",
                label: "Help: Getting Started with HexRS",
                category: "Help",
                shortcut: "",
                action: AppAction::RunCommand("help.guide".to_owned()),
            },
            CommandDescriptor {
                id: "help.first_3d_game",
                label: "Help: Your First 3D Game",
                category: "Help",
                shortcut: "",
                action: AppAction::RunCommand("help.first_3d_game".to_owned()),
            },
            CommandDescriptor {
                id: EXTENSIONS_GUIDE,
                label: "Help: Writing an Extension",
                category: "Help",
                shortcut: "",
                action: AppAction::RunCommand(EXTENSIONS_GUIDE.to_owned()),
            },
        ]
    }

    pub(in crate::app) fn hidl_project_run_command(&mut self, id: &str) -> bool {
        match id {
            "hidl.new_project" => self.hidl_project_open_wizard(),
            "hidl.project_settings" => self.hidl_project_open_config(),
            _ => match GUIDES.iter().find(|(command, ..)| *command == id) {
                Some((_, title, text)) => self.hidl_project_open_guide(title, text),
                None => return false,
            },
        }
        true
    }

    /// A guide is a file beside the settings, written again when Hex has a newer one, and opens as a page.
    fn hidl_project_open_guide(&mut self, title: &str, guide: &str) {
        let settings = self.session_state.controller.paths().map(|paths| paths.settings_file.clone());
        let folder = settings.as_deref().and_then(Path::parent).map_or_else(std::env::temp_dir, Path::to_path_buf);
        let file = folder.join("guides").join(format!("{title}.md"));
        let written = if fs::read_to_string(&file).is_ok_and(|text| text == guide) {
            Ok(())
        } else {
            fs::create_dir_all(folder.join("guides")).and_then(|()| fs::write(&file, guide))
        };
        match written {
            Ok(()) => {
                // The other workspaces would cover the page.
                self.shell_switch_mode(WorkspaceMode::Dawn);
                self.open_file_at(file, None, None);
            }
            Err(err) => self.set_status(format!("The guide can't be opened: {err}"), true),
        }
    }

    pub(in crate::app) fn hidl_project_open_wizard(&mut self) {
        let default_parent = self
            .primary_root()
            .and_then(|p| p.parent().map(Path::to_path_buf))
            .or_else(crate::app::dawn_extras::onboarding::starter_folder)
            .map(|folder| folder.to_string_lossy().into_owned())
            .unwrap_or_default();
        let window = match self.hidl_project_state.wizard {
            Some(window) => {
                if !self.window_is_open(window)
                    && let Some(wizard) = self.ui.get_mut::<NewHidlProjectWindow>(window.body)
                {
                    wizard.begin();
                }
                window
            }
            None => {
                let frame = FloatingWindow::new("New Project")
                    .with_icon("new_folder")
                    .with_size(WindowSize::Large)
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

    /// The wizard on the card of a 3D game, for who asks from the Engine workspace.
    pub(in crate::app) fn hidl_project_open_game_wizard(&mut self) {
        self.hidl_project_open_wizard();
        let wizard = self.hidl_project_state.wizard.and_then(|w| self.ui.get_mut::<NewHidlProjectWindow>(w.body));
        if let Some(wizard) = wizard {
            wizard.template = ProjectTemplate::Scene3d;
        }
    }

    pub(in crate::app) fn hidl_project_open_config(&mut self) {
        let root = self.primary_root().unwrap_or_else(|| PathBuf::from("."));
        let path = root.join("project.hor");
        let source = match fs::read_to_string(&path) {
            Ok(source) => Some(source),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => {
                self.set_status(format!("{} can't be read: {error}", path.display()), true);
                return;
            }
        };
        let manifest = source.as_deref().map_or_else(
            || {
                let mut m = HidlProjectManifest::default();
                if let Some(name) = root.file_name().and_then(|n| n.to_str()) {
                    m.name = name.to_owned();
                    m.window.title = name.to_owned();
                }
                m
            },
            parse_project_hor,
        );
        // Closed without saving it still has what was changed.
        let same = self.hidl_project_state.manifest_path.replace(path.clone()) == Some(path);
        let title = format!("HIDL Project Configuration — {}", manifest.name);
        let window = match self.hidl_project_state.config {
            Some(window) => {
                if let Some(config) = self.ui.get_mut::<HidlProjectConfigWindow>(window.body)
                    && !(same && config.dirty)
                {
                    config.set_manifest(source, manifest);
                }
                window
            }
            None => {
                let frame = FloatingWindow::new("")
                    .with_icon("settings_gear")
                    .with_size(WindowSize::Large)
                    .with_fixed_height(crate::hidl_project::config_ui::CONFIG_HEIGHT)
                    .with_body_padding(0.0);
                let config = HidlProjectConfigWindow::new(source, manifest);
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

    /// Puts what was changed in the window into the text that the file has now.
    pub(super) fn hidl_project_save_config(&mut self) {
        let (Some(path), Some(window)) = (self.hidl_project_state.manifest_path.clone(), self.hidl_project_state.config) else {
            return;
        };
        let Some(config) = self.ui.get_mut::<HidlProjectConfigWindow>(window.body) else {
            return;
        };
        let source = match fs::read_to_string(&path) {
            Ok(source) => Ok(Some(source)),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error.to_string()),
        };
        let saved = source.and_then(|source| config.text_from(source.as_deref())).and_then(|text| {
            write_atomic(&path, text.as_bytes()).map_err(|error| error.to_string())?;
            Ok(text)
        });
        match saved {
            Ok(text) => {
                let manifest = parse_project_hor(&text);
                config.set_manifest(Some(text), manifest);
                self.set_status(format!("Saved {}", path.display()), false);
            }
            Err(error) => self.set_status(format!("{} is not saved: {error}", path.display()), true),
        }
    }

    #[cfg(test)]
    pub(super) fn hidl_project_config_test(&mut self, change: impl FnOnce(&mut HidlProjectConfigWindow)) {
        let window = self.hidl_project_state.config.expect("the window");
        change(self.ui.get_mut(window.body).expect("its body"));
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
                        let before = self.primary_root().and_then(|root| root.parent().map(PathBuf::from));
                        let start = before.unwrap_or_default().to_string_lossy().into_owned();
                        let request = FileDialogRequest::folder("Parent Folder", start);
                        if let Some(folder) = PlatformDialogs::open_folder(&request)
                            && let Some(wizard) = self.ui.get_mut::<NewHidlProjectWindow>(id)
                        {
                            wizard.set_parent_dir(folder);
                            self.ui.request_redraw();
                        }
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
                            // Hex wrote every file in it.
                            self.tools.policy.set_trust(&root, true);
                            let is_scene = entry.to_string_lossy().ends_with(".scene.hor");
                            self.queue.push(AppAction::OpenFolder(root));
                            self.queue.push(AppAction::OpenFile(entry));
                            // A game begins with its scene, which the Engine shows. It has just done so if it was open.
                            if is_scene && !self.engine_on_show() && self.module_enabled(crate::modules::ModuleId::Engine) {
                                self.queue.push(AppAction::RunCommand("engine.open_in_engine".to_owned()));
                            }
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
                    ConfigEvent::OpenScripts => self.script_runs_open(Place::Run),
                    ConfigEvent::Save => self.hidl_project_save_config(),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::args::LaunchOptions;
    use crate::app::shortcut_tests::app;
    use crate::app::typing_tests::Window;
    use crate::hidl_project::ProjectTemplate;
    use horizon::Typed;
    use horizon_input::{InputEvent, Key, Modifiers};

    #[test]
    fn the_guides_open_as_they_are_in_this_hex() {
        let folder = std::env::temp_dir().join(format!("hex-guide-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        let mut hex = HexApp::new(LaunchOptions::default());
        hex.test_data_dir = Some(folder.clone());
        let mut window = Window(horizon::GameEngine::new(Default::default()));
        window.0.set_scene(hex);
        window.frame();
        let twice = [None, Some("the guide of an older HexRS")];
        for (old, (command, title, text)) in twice.into_iter().flat_map(|old| GUIDES.map(|guide| (old, guide))) {
            let file = folder.join(format!("guides/{title}.md"));
            if let Some(old) = old {
                fs::write(&file, old).expect("written");
            }
            app(&mut window).engine_enter();
            app(&mut window).dispatch(AppAction::RunCommand(command.to_owned()));
            window.frame();
            assert!(!app(&mut window).engine_active(), "the Engine workspace covers the page");
            assert_eq!(fs::read_to_string(&file).expect("the guide"), text);
            assert_eq!(app(&mut window).editor.active_path().and_then(Path::file_name), file.file_name());
        }
        app(&mut window).session_shutdown();
        drop(window);
        let _ = fs::remove_dir_all(&folder);
    }

    fn wizard(window: &mut Window) -> &mut NewHidlProjectWindow {
        let hex = app(window);
        let id = hex.hidl_project_state.wizard.expect("the wizard").body;
        hex.ui.get_mut::<NewHidlProjectWindow>(id).expect("its body")
    }

    fn press(window: &mut Window, key: Key, control: bool) {
        window.0.push_input(InputEvent::Modifiers(Modifiers {
            control: control && !cfg!(target_os = "macos"),
            super_key: control && cfg!(target_os = "macos"),
            ..Modifiers::default()
        }));
        for down in [true, false] {
            window.0.push_typed(Typed::Key { key, down, repeat: false, text: None });
            window.frame();
        }
        window.0.push_input(InputEvent::Modifiers(Modifiers::default()));
        window.frame();
    }

    /// A game begins with its scene in the Engine workspace, also when that was open already, and a program with its code.
    #[test]
    fn a_new_game_shows_its_scene_and_a_new_program_its_code() {
        let folder = std::env::temp_dir().join(format!("hex-begin-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).expect("a folder");
        let mut hex = HexApp::new(LaunchOptions::default());
        hex.test_data_dir = Some(folder.join("data"));
        let mut window = Window(horizon::GameEngine::new(Default::default()));
        window.0.set_scene(hex);
        window.frame();
        let scene = "scenes/Main.scene.hor";
        for (name, template, engine_before, entry) in [
            ("Coins", ProjectTemplate::Scene2d, false, scene),
            ("Yard", ProjectTemplate::Scene3d, false, scene),
            ("Second", ProjectTemplate::Scene2d, true, scene),
            ("Lines", ProjectTemplate::CliScript, false, "src/main.hor"),
        ] {
            if engine_before {
                app(&mut window).engine_enter();
            } else {
                app(&mut window).engine_leave();
            }
            app(&mut window).hidl_project_open_wizard();
            window.frame();
            wizard(&mut window).template = template;
            wizard(&mut window).set_parent_dir(folder.to_string_lossy());
            window.types(name);
            press(&mut window, Key::Enter, false);
            for _ in 0..5 {
                window.frame();
            }
            let entry = folder.join(name).join(entry);
            assert_eq!(wizard(&mut window).error, None, "{name}");
            assert!(entry.is_file(), "{name}");
            let hex = app(&mut window);
            if template == ProjectTemplate::CliScript {
                assert!(!hex.engine_active(), "{name}");
            } else {
                assert!(hex.engine_active(), "{name}");
                assert_eq!(hex.engine_shown(), Some(entry.as_path()), "{name}");
                // Back in the code there is the text of the same scene.
                hex.engine_leave();
                window.frame();
            }
            let hex = app(&mut window);
            if !engine_before {
                assert_eq!(hex.editor.active_path(), Some(entry.as_path()), "{name}");
            }
        }
        app(&mut window).session_shutdown();
        drop(window);
        let _ = fs::remove_dir_all(&folder);
    }

    /// The way a new person goes: a name, the 3D card, Create. The second one of the same name is refused.
    #[test]
    fn a_name_a_card_and_enter_make_a_3d_game() {
        let folder = std::env::temp_dir().join(format!("hex-wizard-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).expect("a folder");
        let mut hex = HexApp::new(LaunchOptions::default());
        hex.test_data_dir = Some(folder.join("data"));
        let mut window = Window(horizon::GameEngine::new(Default::default()));
        window.0.set_scene(hex);
        window.frame();
        for turn in 0..2 {
            assert!(app(&mut window).hidl_project_run_command("hidl.new_project"));
            for _ in 0..40 {
                window.frame();
            }
            if turn == 0 {
                // A folder that is counted from another one could be anywhere.
                wizard(&mut window).set_parent_dir("games/new");
                press(&mut window, Key::Enter, false);
                let error = wizard(&mut window).error.clone().expect("it says no");
                assert!(error.contains("from the beginning"), "{error}");
                assert!(!Path::new("games").exists());
            }
            wizard(&mut window).set_parent_dir(folder.to_string_lossy());
            if turn == 0 {
                // The suggested name is selected, so it goes with the first letter.
                window.types("Yarn");
                press(&mut window, Key::A, true);
                window.types("Yard");
            }
            let card = wizard(&mut window).card(ProjectTemplate::Scene3d).expect("a card");
            window.click(card.x, card.y);
            assert_eq!(wizard(&mut window).template, ProjectTemplate::Scene3d);
            press(&mut window, Key::Enter, false);
            assert_eq!(wizard(&mut window).name(), "Yard");
            assert_eq!(wizard(&mut window).namespace(), "Yard");
            let scene = folder.join("Yard/scenes/Main.scene.hor");
            if turn == 0 {
                assert_eq!(wizard(&mut window).error, None);
                assert!(scene.is_file());
                fs::write(&scene, "mine").expect("written");
            } else {
                let error = wizard(&mut window).error.clone().expect("it says no");
                assert!(error.contains("There is already a Yard"), "{error}");
                assert_eq!(fs::read_to_string(&scene).expect("the scene"), "mine");
            }
        }
        app(&mut window).session_shutdown();
        drop(window);
        let _ = fs::remove_dir_all(&folder);
    }
}
