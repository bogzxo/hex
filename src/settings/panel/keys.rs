//! The keyboard shortcuts of Hex as rows of Horizon's page, and what becomes of a change.
use super::{Before, SettingsPanel, SettingsPanelEvent, SettingsPanelTab};
use crate::app::commands::{canonical_command_id, key_place};
use crate::palette::other_names;
use crate::settings::keybindings::{
    DEFAULT_EXTRAS, KeyBindingEntry, Keybindings, VISUAL_STUDIO_EXTRAS, chords_overlap, keys_shown,
};
use horizon_ui::commands::{KeyChord, format_chord, parse_chord};
use horizon_ui::shortcuts::{KeysFrom, Shortcut, ShortcutsEvent};
use horizon_ui::theme::Tone;
use std::collections::HashSet;

impl SettingsPanel {
    /// Shows the keys as they are now.
    pub(super) fn show_shortcuts(&mut self) {
        let keys = self.keybindings.borrow();
        let set = if keys.visual_studio_layer_on() { "Visual Studio" } else { "Default" };
        set.clone_into(&mut self.shortcuts.set);
        self.shortcuts.set_rows(rows(&keys));
    }

    /// Does what somebody changed or pressed on the page of shortcuts.
    pub(super) fn follow_shortcuts(&mut self) {
        for event in self.shortcuts.take_events() {
            match event {
                ShortcutsEvent::Give { id, keys } => self.give(&id, &keys),
                ShortcutsEvent::Settle { id, keys, others_keep } => {
                    let others = self.others_on(&id, &keys);
                    let says = if others_keep {
                        format!("{} is now also bound to {}", self.name_of(&id), keys_shown(&keys))
                    } else {
                        let them = if others.len() == 1 { others[0].clone() } else { format!("{} others", others.len()) };
                        format!("{} is now bound to {}, removed from {them}", self.name_of(&id), keys_shown(&keys))
                    };
                    self.change_keys(|all| all.rebind(&id, &keys, others_keep), says);
                }
                ShortcutsEvent::Clear { id } => {
                    let says = format!("Shortcut of {} removed", self.name_of(&id));
                    self.change_keys(|all| all.rebind(&id, "", true), says);
                }
                ShortcutsEvent::PutBack { id } => {
                    let usual = self.keybindings.borrow().usual_shortcut_of(&id).map(keys_shown).unwrap_or_default();
                    let says = match usual.as_str() {
                        "" => format!("Shortcut of {} reset to none", self.name_of(&id)),
                        usual => format!("Shortcut of {} reset to {usual}", self.name_of(&id)),
                    };
                    self.change_keys(|all| all.reset_command(&id), says);
                }
                ShortcutsEvent::PutBackAll => self.put_back_all(),
                ShortcutsEvent::Close if self.is_over_settings => {
                    self.is_over_settings = false;
                    self.tab = SettingsPanelTab::Preferences;
                }
                ShortcutsEvent::Close => self.events.push(SettingsPanelEvent::CloseRequested),
            }
        }
    }

    /// New keys for a command. If they mean another command already, the page asks first.
    pub(super) fn give(&mut self, id: &str, keys: &str) {
        let others = self.others_on(id, keys);
        if !others.is_empty() {
            self.shortcuts.ask(id, keys, others);
            return;
        }
        let mut says = format!("{} is now bound to {}", self.name_of(id), keys_shown(keys));
        let extension = {
            let all = self.keybindings.borrow();
            parse_chord(keys).and_then(|chord| all.extensions_on(chord).next().map(|shortcut| shortcut.display_name()))
        };
        if let Some(extension) = extension {
            says.push_str(&format!(". Overrides the shortcut of the extension command {extension}"));
        }
        self.change_keys(|all| all.rebind(id, keys, true), says);
    }

    fn others_on(&self, id: &str, keys: &str) -> Vec<String> {
        let all = self.keybindings.borrow();
        let others = parse_chord(keys).map(|chord| all.others_on(chord, id)).unwrap_or_default();
        others.into_iter().map(|other| name_and_group(other).0.to_owned()).collect()
    }

    pub(super) fn name_of(&self, id: &str) -> String {
        let all = self.keybindings.borrow();
        let entry = all.entries().iter().find(|entry| entry.command_id == id);
        entry.map_or_else(|| id.to_owned(), |entry| name_and_group(entry).0.to_owned())
    }

    pub(super) fn put_back_all(&mut self) {
        let before = self.keybindings.borrow().clone();
        let count = before.hand_keys().len();
        if count == 0 {
            return;
        }
        self.before = Some(Before { scope: self.scope, values: Vec::new(), keys: Some(Box::new(before)) });
        self.change_keys(
            |all| {
                all.reset_all();
                true
            },
            "All shortcuts reset to their defaults".to_owned(),
        );
        let message = match count {
            1 => "1 shortcut reset to its default".to_owned(),
            _ => format!("{count} shortcuts reset to their defaults"),
        };
        self.events.push(SettingsPanelEvent::CanTakeBack { message });
    }

    fn change_keys(&mut self, change: impl FnOnce(&mut Keybindings) -> bool, says: String) {
        if change(&mut self.keybindings.borrow_mut()) {
            self.keys_changed();
            if self.save_keys().is_ok() {
                self.shortcuts.say(says, Tone::Neutral);
            }
        }
    }

    pub(super) fn keys_changed(&mut self) {
        self.events.push(SettingsPanelEvent::KeybindingsChanged);
        self.show_shortcuts();
    }

    pub(super) fn save_keys(&mut self) -> Result<(), String> {
        let Some(files) = &self.files else {
            return Err("no file for the keyboard shortcuts".to_owned());
        };
        let saved = self.keybindings.borrow().save_to(files.storage.as_ref(), &files.keys).map(drop).map_err(|error| error.to_string());
        if let Err(message) = &saved {
            self.shortcuts.say(message, Tone::Danger);
            self.events.push(SettingsPanelEvent::SaveFailed { message: message.clone() });
        }
        saved
    }
}

/// `View: Zoom In` is Zoom In, and belongs to View.
fn name_and_group(entry: &KeyBindingEntry) -> (&str, &str) {
    entry.label.split_once(": ").map_or((entry.label.as_str(), entry.category.as_str()), |(group, name)| (name, group))
}

/// Every command and every shortcut of an extension.
pub(super) fn rows(all: &Keybindings) -> Vec<Shortcut> {
    let own: HashSet<_> = all.hand_keys().into_iter().map(|(command, _)| command).collect();
    let clashes = all.conflicts();
    let layer = if all.visual_studio_layer_on() { VISUAL_STUDIO_EXTRAS } else { &[] };
    let extras: Vec<_> = DEFAULT_EXTRAS
        .iter()
        .chain(layer)
        .filter_map(|&(command, keys)| Some((canonical_command_id(command), parse_chord(keys)?)))
        .filter(|&(command, keys)| !is_taken(all, command, keys))
        .collect();
    let of_hex = all.entries().iter().map(|entry| {
        let id = canonical_command_id(&entry.command_id);
        let main = parse_chord(&entry.shortcut);
        let others = extras.iter().filter(|(command, keys)| *command == id && Some(*keys) != main).map(|(_, keys)| *keys);
        let (name, group) = name_and_group(entry);
        Shortcut {
            id: entry.command_id.clone(),
            name: name.to_owned(),
            group: group.to_owned(),
            keys: main.into_iter().chain(others).map(format_chord).collect(),
            place: key_place(id).says().to_owned(),
            from: if own.contains(&entry.command_id) { KeysFrom::Own } else { KeysFrom::Program },
            also: other_names(id).flat_map(|names| names.split(", ")).map(str::to_owned).collect(),
            clashes: clashes.contains(entry.command_id.as_str()),
            fixed: None,
        }
    });
    let of_extensions = all.extension_keys().iter().map(|shortcut| Shortcut {
        id: format!("{}/{}", shortcut.extension, shortcut.name),
        name: shortcut.name.clone(),
        keys: vec![shortcut.key.clone()],
        from: KeysFrom::Added(shortcut.extension.clone()),
        fixed: Some(format!("Defined by the extension {}", shortcut.extension)),
        ..Shortcut::default()
    });
    of_hex.chain(of_extensions).collect()
}

/// Whether other commands have the second keys of a command as their own, which go first.
fn is_taken(all: &Keybindings, command: &str, keys: KeyChord) -> bool {
    let place = key_place(command);
    all.entries().iter().any(|entry| {
        canonical_command_id(&entry.command_id) != command
            && key_place(&entry.command_id) == place
            && parse_chord(&entry.shortcut).is_some_and(|other| chords_overlap(keys, other))
    })
}
