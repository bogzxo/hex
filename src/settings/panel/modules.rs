//! The parts of Hex that can be switched off.
use crate::modules::{ModuleId, ModuleRegistry};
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

fn row(id: ModuleId, modules: &ModuleRegistry) -> UiSetting {
    let help = match id.binary_name().filter(|_| modules.is_missing(id)) {
        Some(program) => format!("{} Its program {program} isn't beside Hex. Install Hex again.", id.description()),
        None => id.description().to_owned(),
    };
    let mut row = UiSetting::new(id.setting_key(), id.title(), SettingKind::Flag, help).group(MODULES).stays_here();
    row.keywords = format!("module {}", id.id());
    row
}

/// The settings of the modules whose program isn't there.
pub fn missing(modules: &ModuleRegistry) -> Vec<&'static str> {
    ModuleId::ALL.into_iter().filter(|id| modules.is_missing(*id)).map(ModuleId::setting_key).collect()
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
