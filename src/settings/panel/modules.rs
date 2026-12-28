//! The parts of Hex that can be switched off, and those among them that are programs of their own and can be installed.
use super::SettingsPanelEvent;
use crate::modules::{ModuleId, ModuleInstallState, ModuleRegistry};
use crate::settings::model::HexSettings;
use crate::settings::ui::MODULES;
use horizon_hidl::Value;
use horizon_ui::settings::{SettingKind, SettingsSource, UiSetting};
use std::{cell::RefCell, rc::Rc};

pub struct ModuleSettingsSource {
    settings: Rc<RefCell<HexSettings>>,
    rows: Vec<UiSetting>,
}

impl ModuleSettingsSource {
    pub fn new(settings: Rc<RefCell<HexSettings>>, modules: &ModuleRegistry) -> Self {
        Self { settings, rows: ModuleId::ALL.map(|id| row(id, modules)).into() }
    }
}

/// The modules that are programs of their own.
fn programs() -> impl Iterator<Item = ModuleId> {
    ModuleId::ALL.into_iter().filter(|id| id.binary_name().is_some())
}

/// Whether a press on the button of a module installs it or removes it, and what the button says.
fn button(state: &ModuleInstallState) -> Option<(bool, &'static str)> {
    match state {
        ModuleInstallState::NotInstalled | ModuleInstallState::Error(_) => Some((true, "Install")),
        ModuleInstallState::Installed { dev_fallback: true, .. } => Some((true, "Install the Release")),
        ModuleInstallState::Installed { .. } => Some((false, "Uninstall")),
        ModuleInstallState::BuiltIn | ModuleInstallState::Downloading => None,
    }
}

fn row(id: ModuleId, modules: &ModuleRegistry) -> UiSetting {
    let state = modules.install_state(id);
    let help = match state {
        ModuleInstallState::Error(why) => format!("{} It couldn't be installed: {why}", id.description()),
        _ => id.description().to_owned(),
    };
    let button = button(state).filter(|_| id.binary_name().is_some()).map(|(_, says)| says);
    let mut row = UiSetting::new(id.setting_key(), id.title(), SettingKind::Flag, help).group(MODULES).buttons(button).stays_here();
    row.keywords = format!("module {}", id.id());
    row
}

/// What stands beside the names of the modules that are programs of their own.
pub fn badges(modules: &ModuleRegistry) -> Vec<(&'static str, &'static str)> {
    programs().map(|id| (id.setting_key(), modules.install_state(id).badge())).collect()
}

/// What the button in the row `key` asks for.
pub fn pressed(modules: &ModuleRegistry, key: &str) -> Option<SettingsPanelEvent> {
    let id = programs().find(|id| id.setting_key() == key)?;
    let (install, _) = button(modules.install_state(id))?;
    Some(SettingsPanelEvent::Module { id, install })
}

fn of_key(key: &str) -> Option<ModuleId> {
    ModuleId::ALL.into_iter().find(|id| id.setting_key() == key)
}

impl SettingsSource for ModuleSettingsSource {
    fn section(&self) -> &str {
        "modules"
    }

    fn settings(&self) -> &[UiSetting] {
        &self.rows
    }

    fn get(&self, key: &str) -> Option<Value> {
        Some(Value::Bool(self.settings.borrow().module_enabled(of_key(key)?.id())))
    }

    fn is_modified(&self, key: &str) -> bool {
        of_key(key).is_some_and(|id| self.settings.borrow().module_enabled(id.id()) != id.default_enabled())
    }

    fn set(&mut self, key: &str, value: Value) {
        if let (Some(id), Value::Bool(is_on)) = (of_key(key), value) {
            self.settings.borrow_mut().set_module_enabled(id.id(), is_on);
        }
    }

    fn reset(&mut self, key: &str) {
        if let Some(id) = of_key(key) {
            self.settings.borrow_mut().set_module_enabled(id.id(), id.default_enabled());
        }
    }

    fn default_value(&self, key: &str) -> Option<Value> {
        Some(Value::Bool(of_key(key)?.default_enabled()))
    }
}
