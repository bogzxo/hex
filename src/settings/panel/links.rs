//! Rows with nothing but buttons: what is set on another page, so that a search in the settings finds it, and the settings as files.
use crate::settings::ui::{EXTENSIONS, KEYS, OWN_FILES};
use horizon_hidl::Value;
use horizon_ui::settings::{SettingKind, SettingsSource, UiSetting};

pub const SHORTCUTS: &str = "link.shortcuts";

struct Link {
    key: &'static str,
    group: &'static str,
    name: &'static str,
    says: &'static str,
    /// Further words that a search finds it by.
    words: &'static str,
    /// Each button and the command it runs. The page of the shortcuts is in the same window, so it has none.
    buttons: &'static [(&'static str, &'static str)],
}

const LINKS: [Link; 5] = [
    Link {
        key: SHORTCUTS,
        group: KEYS,
        name: "Keyboard Shortcuts",
        says: "Which keys do what. Every command can have others, and a key that is used twice is marked.",
        words: "keybindings hotkeys binding key",
        buttons: &[("Open", "")],
    },
    Link {
        key: "link.extensions",
        group: EXTENSIONS,
        name: "Installed Extensions",
        says: "What was added to Hex, what each of them may do, and where to put one of your own.",
        words: "plugins addons marketplace",
        buttons: &[("Open", "help.extensions")],
    },
    Link {
        key: "link.profile",
        group: OWN_FILES,
        name: "Move Settings",
        says: "Your settings and shortcuts in one file, for another computer. Importing one shows first what would change.",
        words: "profile export import transfer backup sync share computer",
        buttons: &[("Export...", "settings.export"), ("Import...", "settings.import")],
    },
    Link {
        key: "link.settings_file",
        group: OWN_FILES,
        name: "Settings as a File",
        says: "The same settings as text, to copy them or to keep them in Git.",
        words: "settings.hor json open edit",
        buttons: &[("Open", "settings.open_file")],
    },
    Link {
        key: "link.keys_file",
        group: OWN_FILES,
        name: "Shortcuts as a File",
        says: "Only the keys that you changed.",
        words: "keys.hor keybindings json open edit",
        buttons: &[("Open", "keybindings.open_file")],
    },
];

pub struct LinksSource {
    rows: Vec<UiSetting>,
}

impl LinksSource {
    pub fn new() -> Self {
        let row = |link: &Link| {
            let buttons = link.buttons.iter().map(|(says, _)| *says);
            UiSetting::new(link.key, link.name, SettingKind::Text, link.says).group(link.group).keywords(link.words).buttons(buttons).buttons_only()
        };
        Self { rows: LINKS.iter().map(row).collect() }
    }
}

/// The command that a button of the row `key` runs.
pub fn pressed(key: &str, which: usize) -> Option<&'static str> {
    Some(LINKS.iter().find(|link| link.key == key)?.buttons.get(which)?.1)
}

impl SettingsSource for LinksSource {
    fn section(&self) -> &str {
        "links"
    }

    fn settings(&self) -> &[UiSetting] {
        &self.rows
    }

    fn get(&self, _key: &str) -> Option<Value> {
        None
    }

    fn is_modified(&self, _key: &str) -> bool {
        false
    }

    fn set(&mut self, _key: &str, _value: Value) {}

    fn reset(&mut self, _key: &str) {}

    fn default_value(&self, _key: &str) -> Option<Value> {
        None
    }
}
