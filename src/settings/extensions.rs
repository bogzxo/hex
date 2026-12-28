//! The settings extensions declare, as rows of the Settings window.
//!
//! Port of `ExtensionSettingsSource`: every setting of every enabled extension (a title, what it
//! does, its kind and its default each) is a row like any other one under `Extensions · <name>`,
//! with its help under the name, a reset while it differs from its default, and found by the
//! search. The values live in [`HexSettings::extension_settings`] (the `extensions` section of
//! `settings.hor`); the host keeps them in step with the extensions' own copy (see
//! `HexApp::preferences_sync_extension_settings`).
//!
//! A source is built from [`ExtensionSettingsGroup`]s, a copy of what the extensions declare, so
//! it never reaches into the extension host.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use horizon_hidl::Value;
use horizon_ui::settings::{SettingKind, SettingsSections, SettingsSource, UiSetting};

use super::model::HexSettings;
use crate::extensions::{ExtensionSetting, ExtensionSettingKind};

/// What a row's group starts with (`EXTENSION_SECTION`).
pub const EXTENSION_SECTION: &str = "Extensions · ";

/// The settings one extension declares, by its id and name.
#[derive(Debug, Clone, PartialEq)]
pub struct ExtensionSettingsGroup {
    pub id: String,
    pub name: String,
    pub settings: Vec<ExtensionSetting>,
}

/// The key of a setting's row, which no other source has: the extension's id and the setting's key.
#[must_use]
pub fn extension_row_key(id: &str, key: &str) -> String {
    format!("extension_{id}_{key}")
}

fn row_of(key: &str, group: &ExtensionSettingsGroup, setting: &ExtensionSetting) -> UiSetting {
    let section = format!("{EXTENSION_SECTION}{}", group.name);
    let title = setting.title.clone();
    let about = setting.about.clone();
    match setting.kind {
        // A number with ends is kept between them, a slider when the extension asks for one, in
        // the steps it says.
        ExtensionSettingKind::Number => {
            let ranged = setting.ranged();
            let mut row = UiSetting::new(key, title, SettingKind::Number, about)
                .group(section)
                .range(
                    if ranged { setting.least as f32 } else { 0.0 },
                    if ranged { setting.most as f32 } else { 0.0 },
                )
                .step(if setting.step > 0.0 { setting.step as f32 } else { 1.0 });
            if setting.slider && ranged {
                row = row.slider();
            }
            row
        }
        ExtensionSettingKind::Flag => {
            UiSetting::new(key, title, SettingKind::Flag, about).group(section)
        }
        ExtensionSettingKind::Choice => UiSetting::new(key, title, SettingKind::Choice, about)
            .group(section)
            .choices(setting.choices.clone())
            .choice_labels(setting.labels.clone())
            .choice_help(setting.help.clone()),
        ExtensionSettingKind::Path => UiSetting::new(key, title, SettingKind::Text, about)
            .group(section)
            .placeholder("a path")
            .stays_here(),
        ExtensionSettingKind::Text => {
            // Nobody says of an extension whether a text of it is a password.
            UiSetting::new(key, title, SettingKind::Text, about).group(section).stays_here()
        }
    }
}

/// `SettingsSource` over the extensions' declared settings.
pub struct ExtensionSettingsSource {
    settings: Rc<RefCell<HexSettings>>,
    catalog: Vec<UiSetting>,
    /// The extension (by id) and its setting behind a row, by the row's key.
    told: HashMap<String, (String, ExtensionSetting)>,
}

impl ExtensionSettingsSource {
    pub fn new(settings: Rc<RefCell<HexSettings>>, groups: &[ExtensionSettingsGroup]) -> Self {
        let mut catalog = Vec::new();
        let mut told = HashMap::new();
        for group in groups {
            for setting in &group.settings {
                let key = extension_row_key(&group.id, &setting.key);
                if told
                    .insert(key.clone(), (group.id.clone(), setting.clone()))
                    .is_some()
                {
                    continue;
                }
                catalog.push(row_of(&key, group, setting));
            }
        }
        Self {
            settings,
            catalog,
            told,
        }
    }

    /// What the setting holds now, made to fit (a number past its ends shown at the end it is kept
    /// to, a choice that is not one shown as the default).
    fn now(&self, id: &str, setting: &ExtensionSetting) -> Value {
        let stored = {
            let held = self.settings.borrow();
            held.extension_settings
                .iter()
                .find(|(owner, _)| owner.eq_ignore_ascii_case(id))
                .and_then(|(_, values)| values.get(&setting.key).cloned())
        };
        match setting.kind {
            ExtensionSettingKind::Number | ExtensionSettingKind::Choice => stored
                .and_then(|value| setting.fitted(&value))
                .unwrap_or_else(|| setting.default.clone()),
            ExtensionSettingKind::Flag => match stored {
                Some(flag @ Value::Bool(_)) => flag,
                _ => setting.default.clone(),
            },
            ExtensionSettingKind::Text | ExtensionSettingKind::Path => match stored {
                Some(text @ Value::String(_)) => text,
                _ => setting.default.clone(),
            },
        }
    }
}

fn written(value: &Value) -> String {
    horizon_hidl::write_value(value)
}

impl SettingsSource for ExtensionSettingsSource {
    fn section(&self) -> &str {
        SettingsSections::EXTENSIONS
    }

    fn settings(&self) -> &[UiSetting] {
        &self.catalog
    }

    fn get(&self, key: &str) -> Option<Value> {
        let (id, setting) = self.told.get(key)?;
        Some(self.now(id, setting))
    }

    fn is_modified(&self, key: &str) -> bool {
        self.told
            .get(key)
            .is_some_and(|(id, setting)| written(&self.now(id, setting)) != written(&setting.default))
    }

    fn set(&mut self, key: &str, value: Value) {
        let Some((id, setting)) = self.told.get(key).cloned() else {
            return;
        };
        // Only a value of the setting's own kind, a number brought between its ends and a choice
        // that is one of its choices. A page never hands it anything else but a test might.
        let Some(fits) = setting.fitted(&value) else {
            return;
        };
        let mut held = self.settings.borrow_mut();
        let owner = held
            .extension_settings
            .keys()
            .find(|owner| owner.eq_ignore_ascii_case(&id))
            .cloned()
            .unwrap_or_else(|| id.to_ascii_lowercase());
        // A value equal to the default is not kept, so the file only holds what was changed.
        if written(&fits) == written(&setting.default) {
            if let Some(values) = held.extension_settings.get_mut(&owner) {
                values.remove(&setting.key);
            }
        } else {
            held.extension_settings
                .entry(owner)
                .or_default()
                .insert(setting.key.clone(), fits);
        }
    }

    fn reset(&mut self, key: &str) {
        let Some((id, setting)) = self.told.get(key).cloned() else {
            return;
        };
        let mut held = self.settings.borrow_mut();
        if let Some(values) = held
            .extension_settings
            .iter_mut()
            .find(|(owner, _)| owner.eq_ignore_ascii_case(&id))
            .map(|(_, values)| values)
        {
            values.remove(&setting.key);
        }
    }

    fn default_value(&self, key: &str) -> Option<Value> {
        self.told.get(key).map(|(_, setting)| setting.default.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::extensions::{ExtensionSetting, ExtensionSettingKind};

    fn flag(key: &str, default: bool) -> ExtensionSetting {
        ExtensionSetting {
            key: key.into(),
            title: key.into(),
            about: String::new(),
            kind: ExtensionSettingKind::Flag,
            default: Value::Bool(default),
            choices: Vec::new(),
            labels: Vec::new(),
            help: Vec::new(),
            least: 0.0,
            most: 0.0,
            step: 0.0,
            slider: false,
            is_whole: false,
        }
    }

    fn source() -> (Rc<RefCell<HexSettings>>, ExtensionSettingsSource) {
        let settings = Rc::new(RefCell::new(HexSettings::default()));
        let groups = vec![ExtensionSettingsGroup {
            id: "demo".into(),
            name: "Demo".into(),
            settings: vec![flag("loud", false)],
        }];
        let source = ExtensionSettingsSource::new(Rc::clone(&settings), &groups);
        (settings, source)
    }

    #[test]
    fn a_row_per_declared_setting_under_its_extension() {
        let (_, source) = source();
        let rows = source.settings();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].key, "extension_demo_loud");
        assert_eq!(rows[0].group, "Extensions · Demo");
        assert_eq!(rows[0].kind, SettingKind::Flag);
    }

    #[test]
    fn set_get_and_reset_go_through_the_extensions_section() {
        let (settings, mut source) = source();
        assert_eq!(source.get("extension_demo_loud"), Some(Value::Bool(false)));
        assert!(!source.is_modified("extension_demo_loud"));

        source.set("extension_demo_loud", Value::Bool(true));
        assert_eq!(source.get("extension_demo_loud"), Some(Value::Bool(true)));
        assert!(source.is_modified("extension_demo_loud"));
        assert_eq!(
            settings.borrow().extension_settings["demo"]["loud"],
            Value::Bool(true)
        );

        source.reset("extension_demo_loud");
        assert!(!source.is_modified("extension_demo_loud"));
    }

    #[test]
    fn a_value_of_the_wrong_kind_is_not_taken() {
        let (_, mut source) = source();
        source.set("extension_demo_loud", Value::String("yes".into()));
        assert_eq!(source.get("extension_demo_loud"), Some(Value::Bool(false)));
    }
}
