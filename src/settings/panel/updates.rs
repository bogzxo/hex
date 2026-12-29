//! How Hex gets its updates. These two aren't in `settings.hor`: the installer keeps them, as it also reads them without Hex.
use crate::settings::ui::UPDATES;
use horizon_hidl::Value;
use horizon_ui::settings::{SettingKind, SettingsSource, UiSetting};
use std::{cell::RefCell, rc::Rc};

const LOOK: &str = "updates.look";
const LOAD: &str = "updates.load";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UpdateSwitches {
    pub look: bool,
    /// Nothing where Hex can't install an update.
    pub load: Option<bool>,
}

/// Nothing as long as it isn't known, or for a Hex that has no updates.
pub type SharedSwitches = Rc<RefCell<Option<UpdateSwitches>>>;

pub struct UpdatesSource {
    switches: SharedSwitches,
    rows: Vec<UiSetting>,
}

impl UpdatesSource {
    pub fn new(switches: SharedSwitches) -> Self {
        let now = *switches.borrow();
        let row = |key, name, help| UiSetting::new(key, name, SettingKind::Flag, help).group(UPDATES).stays_here();
        let look = now.map(|_| row(LOOK, "Check for Updates at Every Third Start", "Requests one small file from github.com. No usage data is sent."));
        let load = now.and_then(|now| now.load).map(|_| {
            row(LOAD, "Download Updates Automatically", "Updates are installed at the next start. When off, Hex only shows that an update is available.").depends_on(LOOK)
        });
        let rows = look.into_iter().chain(load).map(|row| row.keywords("version upgrade release new")).collect();
        Self { switches, rows }
    }

    fn put(&self, key: &str, is_on: bool) {
        if let Some(now) = &mut *self.switches.borrow_mut() {
            match key {
                LOOK => now.look = is_on,
                _ => now.load = now.load.map(|_| is_on),
            }
        }
    }

    fn is_on(&self, key: &str) -> Option<bool> {
        let now = (*self.switches.borrow())?;
        if key == LOOK { Some(now.look) } else { now.load }
    }
}

impl SettingsSource for UpdatesSource {
    fn section(&self) -> &str {
        "updates"
    }

    fn settings(&self) -> &[UiSetting] {
        &self.rows
    }

    fn get(&self, key: &str) -> Option<Value> {
        self.is_on(key).map(Value::Bool)
    }

    fn is_modified(&self, key: &str) -> bool {
        self.is_on(key) == Some(false)
    }

    fn set(&mut self, key: &str, value: Value) {
        if let Value::Bool(is_on) = value {
            self.put(key, is_on);
        }
    }

    fn reset(&mut self, key: &str) {
        self.put(key, true);
    }

    fn default_value(&self, _key: &str) -> Option<Value> {
        Some(Value::Bool(true))
    }
}
