//! The preset of the look as a row on the page of settings. Choosing one is a command of Hex, which can be undone.
use crate::settings::appearance::{all_presets, current_preset, is_built_in};
use crate::settings::model::HexSettings;
use crate::settings::ui::THEME;
use horizon_hidl::Value;
use horizon_ui::settings::{SettingKind, SettingsSource, UiSetting};
use std::{cell::RefCell, rc::Rc};

pub const PRESET: &str = "preset";
/// What stands there when the settings are none of the presets.
const CUSTOM: &str = "Custom";

pub struct LooksSource {
    settings: Rc<RefCell<HexSettings>>,
    rows: Vec<UiSetting>,
}

impl LooksSource {
    pub fn new(settings: Rc<RefCell<HexSettings>>) -> Self {
        let rows = vec![row(&settings.borrow())];
        Self { settings, rows }
    }
}

/// The preset that the settings are.
fn current(settings: &HexSettings) -> Option<String> {
    let presets = all_presets(settings, cfg!(windows));
    current_preset(settings, settings.terminal.theme_choice(), &presets).map(|preset| preset.name.clone())
}

/// The row as it has to be for these settings. A preset of one's own can be deleted, and a look that is none can become one.
pub fn row(settings: &HexSettings) -> UiSetting {
    let mut names: Vec<_> = all_presets(settings, cfg!(windows)).into_iter().map(|preset| preset.name).collect();
    let button = match current(settings) {
        Some(name) if is_built_in(&name) => None,
        Some(_) => Some("Delete"),
        None => {
            names.push(CUSTOM.to_owned());
            Some("Save as My Own")
        }
    };
    UiSetting::new(PRESET, "Preset", SettingKind::Choice, "A theme with its material, its fonts and its motion in one step.")
        .group(THEME)
        .choices(names)
        .buttons(button)
        // What it consists of goes along by itself.
        .stays_here()
}

/// The command for a preset that was chosen.
pub fn chosen(value: &Value) -> Option<String> {
    match value {
        Value::String(name) if name != CUSTOM => Some(format!("appearance.preset:{name}")),
        _ => None,
    }
}

/// The command for the button below the presets.
pub fn pressed(settings: &HexSettings) -> String {
    if let Some(name) = current(settings) {
        return format!("appearance.delete_preset:{name}");
    }
    let taken = |name: &String| settings.presets.iter().any(|preset| preset.name.eq_ignore_ascii_case(name));
    let name = (1..).map(|number| format!("My Preset {number}")).find(|name| !taken(name)).unwrap_or_default();
    format!("appearance.save_preset:{name}")
}

impl SettingsSource for LooksSource {
    fn section(&self) -> &str {
        PRESET
    }

    fn settings(&self) -> &[UiSetting] {
        &self.rows
    }

    fn get(&self, _key: &str) -> Option<Value> {
        Some(Value::String(current(&self.settings.borrow()).unwrap_or_else(|| CUSTOM.to_owned())))
    }

    fn is_modified(&self, _key: &str) -> bool {
        false
    }

    /// The command does it.
    fn set(&mut self, _key: &str, _value: Value) {}

    fn reset(&mut self, _key: &str) {}

    fn default_value(&self, _key: &str) -> Option<Value> {
        None
    }
}
