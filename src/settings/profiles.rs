//! What somebody set, as one file to take to another computer or to give to somebody.
//!
//! The settings stand in it as in the settings file and the shortcuts in a section beside them. Both files of Hex can be read as a profile too.
//! Keys of services, sign-ins and folders are never in it. Which settings those are is said where their rows are made.
use super::keybindings::parse_keys_hor;
use horizon_hidl::{HidlDocument, HidlObject, Value};
use horizon_ui::settings::{SettingsReadError, SettingsSections};

/// What the file is called if nobody gives it another name.
pub const PROFILE_FILE: &str = "hex-profile.hor";

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Profile {
    /// The section, the key and the value of each.
    pub settings: Vec<(String, String, Value)>,
    /// Commands by their ids and the keys they are on, empty for none.
    pub keys: Vec<(String, String)>,
}

/// The section with the shortcuts. No setting stands in one of this name.
const KEYS: &str = "keys";

impl Profile {
    pub fn is_empty(&self) -> bool {
        self.settings.is_empty() && self.keys.is_empty()
    }

    /// "12 settings and 1 shortcut".
    pub fn count(settings: usize, keys: usize) -> String {
        let count = |count: usize, one: &str| match count {
            0 => None,
            1 => Some(format!("1 {one}")),
            _ => Some(format!("{count} {one}s")),
        };
        let parts: Vec<_> = [count(settings, "setting"), count(keys, "shortcut")].into_iter().flatten().collect();
        if parts.is_empty() { "nothing".to_owned() } else { parts.join(" and ") }
    }

    /// The text of the file.
    pub fn write(&self) -> Result<String, String> {
        let mut sections: Vec<(&str, HidlObject)> = Vec::new();
        for (section, key, value) in &self.settings {
            let at = sections.iter().position(|(name, _)| name == section).unwrap_or_else(|| {
                sections.push((section, HidlObject::new()));
                sections.len() - 1
            });
            sections[at].1 = std::mem::take(&mut sections[at].1).add(key, value.clone());
        }
        let mut settings = sections.into_iter().fold(HidlObject::new(), |all, (name, section)| all.add(name, section));
        if !self.keys.is_empty() {
            settings = settings.add(KEYS, self.keys.iter().fold(HidlObject::new(), |all, (command, keys)| all.add(command, keys.as_str())));
        }
        HidlDocument::new()
            .comment("What somebody set in Hex, to take it to another computer. Import Settings in the palette reads it and shows first")
            .comment("what would change. Keys of services, sign-ins and folders of the computer it is from aren't in it.")
            .comment("Under keys stand commands by their ids and the keys they are on, \"\" for none.")
            .declare("settings", settings, None)
            .write()
            .map_err(|error| error.to_string())
    }

    /// What such a text says. One without settings has at least shortcuts, and the other way round.
    pub fn read(text: &str) -> Result<Self, SettingsReadError> {
        // The file with the shortcuts of Hex itself has nothing else.
        if let Ok(keys) = parse_keys_hor(text) {
            return Ok(Self { settings: Vec::new(), keys });
        }
        let (mut settings, mut keys) = (Vec::new(), Vec::new());
        for (section, values) in SettingsSections::read_text(text)? {
            let Value::Object(values) = values else { continue };
            for (key, value) in values {
                match value {
                    Value::String(value) if section == KEYS => keys.push((key, value)),
                    _ if section == KEYS => {
                        let message = format!("the key of {key} has to stand in quotes");
                        return Err(SettingsReadError { message, line: 0, column: 0 });
                    }
                    _ => settings.push((section.clone(), key, value)),
                }
            }
        }
        Ok(Self { settings, keys })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_was_written_is_read_again() {
        let word = |said: &str| Value::String(said.to_owned());
        let profile = Profile {
            settings: vec![
                ("editor".into(), "theme".into(), word("nord")),
                ("editor".into(), "tab_size".into(), Value::Number(2.0)),
                ("editor".into(), "files_exclude".into(), Value::Array(vec![word("**/target"), word("a \"b\"")].into())),
                ("terminal".into(), "bell".into(), word("none")),
            ],
            keys: vec![("file.save".into(), "Ctrl+Alt+S".into()), ("view.settings".into(), String::new())],
        };
        let text = profile.write().expect("a text");
        assert_eq!(Profile::read(&text).expect("what was written"), profile, "{text}");
        assert!(horizon_hidl::check_syntax(&text).is_ok(), "{text}");
    }

    #[test]
    fn the_files_of_hex_itself_are_profiles_too() {
        let settings = "let settings = {\n\teditor: {\n\t\ttab_size: 2,\n\t},\n};\n";
        assert_eq!(Profile::read(settings).expect("settings").settings.len(), 1);
        let keys = "let keys = {\n\t\"file.save\": \"Ctrl+Alt+S\",\n};\n";
        assert_eq!(Profile::read(keys).expect("keys").keys.len(), 1);
        let wrong = Profile::read("let settings = {\n\teditor: {\n\t\ttab_size: ,\n").expect_err("half of a file");
        assert!(wrong.line > 0, "it says where: {wrong:?}");
    }
}
