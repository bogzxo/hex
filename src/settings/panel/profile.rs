//! The settings and the shortcuts as a [`Profile`], and what one of somewhere else changes.
use super::{Before, SettingsPanel, SettingsPanelEvent};
use crate::settings::keybindings::keys_shown;
use crate::settings::model::{NO_AI, SettingsScope};
use crate::settings::profiles::Profile;
use horizon_hidl::Value;
use horizon_ui::commands::{format_chord, parse_chord};
use horizon_ui::settings::{SettingChange, part_of};

/// What a profile would change here.
#[derive(Debug, Default, PartialEq)]
pub struct ProfileChanges {
    pub settings: Vec<SettingChange>,
    /// It turns AI on that is off here. That isn't among the others, because somebody has to agree to it by itself.
    pub turns_ai_on: Option<SettingChange>,
    /// Commands by their ids and their new keys.
    pub keys: Vec<(String, String)>,
    /// The names of what can't be here what it was there.
    pub not_here: Vec<String>,
    /// Each change by its name and what becomes of it, as it is shown before anything is done.
    pub says: Vec<(String, String)>,
}

impl ProfileChanges {
    pub fn is_empty(&self) -> bool {
        self.settings.is_empty() && self.keys.is_empty()
    }
}

impl SettingsPanel {
    /// Whether it is known by now which fonts and shells there are, without which a setting can't be compared.
    pub fn knows_choices(&self) -> bool {
        self.waits.is_none()
    }

    /// Everything that isn't as it comes. What a project says is its own and not in it.
    pub fn profile(&mut self) -> Profile {
        self.set_scope(SettingsScope::User);
        Profile { settings: self.page.values_to_take_along(), keys: self.keybindings.borrow().hand_keys() }
    }

    pub fn changes_by(&mut self, profile: &Profile) -> ProfileChanges {
        self.set_scope(SettingsScope::User);
        let values: Vec<_> = profile.settings.iter().map(|(_, key, value)| (key.clone(), value.clone())).collect();
        let mut found = self.page.changes_by(&values);
        let turns_ai_on = found.changes.iter().position(|change| change.key == NO_AI && change.value == Value::Bool(false));
        let turns_ai_on = turns_ai_on.map(|at| found.changes.remove(at));
        let arrow = |was: &str, becomes: &str| format!("{was} \u{2192} {becomes}");
        let mut says: Vec<_> = found
            .changes
            .iter()
            .map(|change| (format!("{} \u{b7} {}", part_of(&change.group, ""), change.title), arrow(&change.was, &change.becomes)))
            .collect();
        let (mut keys, mut not_here) = (Vec::new(), found.not_here);
        for (command, wanted) in &profile.keys {
            let now = self.keybindings.borrow().shortcut_of(command).map(str::to_owned);
            let tidy = if wanted.is_empty() { Some(String::new()) } else { parse_chord(wanted).map(format_chord) };
            let (Some(now), Some(tidy)) = (now, tidy) else {
                not_here.push(self.name_of(command));
                continue;
            };
            if now != tidy {
                let shown = |keys: &str| if keys.is_empty() { "none".to_owned() } else { keys_shown(keys) };
                says.push((self.name_of(command), arrow(&shown(&now), &shown(&tidy))));
                keys.push((command.clone(), tidy));
            }
        }
        ProfileChanges { settings: found.changes, turns_ai_on, keys, not_here, says }
    }

    /// Does what [`Self::changes_by`] found. All of it can be taken back at once.
    pub fn take_in(&mut self, changes: &ProfileChanges, from: &str) {
        self.set_scope(SettingsScope::User);
        let values = changes.settings.iter().filter_map(|change| Some((change.key.clone(), self.page.value_of(&change.key)?.clone())));
        let values = values.collect();
        let keys = (!changes.keys.is_empty()).then(|| Box::new(self.keybindings.borrow().clone()));
        self.before = Some(Before { scope: SettingsScope::User, values, keys });
        for change in &changes.settings {
            self.page.enter(&change.key, change.value.clone());
        }
        self.follow_page();
        if !changes.keys.is_empty() {
            for (command, keys) in &changes.keys {
                self.keybindings.borrow_mut().rebind(command, keys, true);
            }
            self.keys_changed();
            let _ = self.save_keys();
        }
        self.look_at_presets();
        let count = Profile::count(changes.settings.len(), changes.keys.len());
        let have = if changes.settings.len() + changes.keys.len() == 1 { "comes" } else { "come" };
        self.events.push(SettingsPanelEvent::CanTakeBack { message: format!("{count} {have} from {from} now") });
    }
}
