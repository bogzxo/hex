//! The terminal's preferences in Hex's Settings window.
//!
//! Port of C# `TerminalSettingsSource` and `TerminalSettingsForm`: every setting Horizon's
//! [`TerminalSettings`] describes becomes a row under `Terminal · <group>`, read and written
//! through the real store ([`HexSettings::terminal`]) and saved in the `terminal` section of the
//! user's `settings.hor` next to the editor section.
//!
//! * Rows that belong to Dusk's own window (`theme`, `scale`, `quake_key`) or to plugins that are
//!   not hosted here (`disabled_plugins`) are not shown; their values in the file are kept as
//!   they are, like every key this port doesn't know.
//! * Windows-only rows (`wsl`) are shown only on Windows.
//! * Nothing here touches the disk or the terminal widget: the host applies the settings it reads
//!   (`Terminal::apply_settings`) after a change.

use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;

use horizon_hidl::Value;
use horizon_terminal::settings::{
    Platform, SettingKind as TermKind, TerminalSettingInfo, TerminalSettings, described,
};
use horizon_ui::settings::{SettingKind, SettingsSections, SettingsSource, UiSetting};

use super::choices::{HostChoices, font_choices, known_choices, profile_choices};
use super::model::{HexSettings, SettingsScope, USUAL_TERMINAL_THEME};
use super::ui::SettingsChangeNotice;

/// Settings this window leaves out (Dusk's own window and unhosted plugins).
const HIDDEN: &[&str] = &["theme", "scale", "quake_key", "disabled_plugins"];

/// How far apart the ends of a number can be for it to be a slider.
const SLIDES_UP_TO: f32 = 3.0;
const SLIDER_STEPS: f32 = 100.0;

/// The terminal settings with Hex's defaults (nothing read, nothing on disk).
#[must_use]
pub fn usual_terminal_settings() -> TerminalSettings {
    TerminalSettings::with_theme_defaults(Platform::current(), USUAL_TERMINAL_THEME, true)
}

/// The group (section of the window) of a terminal setting, `Group` of `TerminalSettingsForm`.
#[must_use]
pub fn terminal_group(key: &str) -> &'static str {
    match key {
        "theme" | "scale" | "font" | "text_scale" | "terminal_minimap" => "Display",
        "animations" | "animation_time" | "cursor_glide" => "Animation",
        "profile" | "wsl" | "close_on_exit" | "start_in" | "shell_integration" => "Shell",
        "highlight_line" | "plain_profiles" | "completion" | "completion_tools"
        | "highlight_output" => "Highlighting",
        "copy_on_select" | "right_click_paste" | "bell" | "clipboard_write" | "quake_key" => {
            "Input and bell"
        }
        "history" | "history_size" | "scrollback" | "restore_sessions" => "Scrollback",
        _ => "Plugins",
    }
}

/// A row's title from its key: the words with a capital first.
fn title_of(key: &str) -> String {
    match key {
        "terminal_minimap" => return "Minimap".to_owned(),
        "wsl" => return "WSL profiles".to_owned(),
        "history" => return "Command history".to_owned(),
        "clipboard_write" => return "Programs may set the clipboard".to_owned(),
        _ => {}
    }
    let mut title = key.replace('_', " ");
    if let Some(first) = title.get(..1) {
        let upper = first.to_uppercase();
        title.replace_range(..1, &upper);
    }
    title
}

fn shown(info: &TerminalSettingInfo, platform: Platform) -> bool {
    !HIDDEN.contains(&info.key) && (platform.windows || !info.windows_only)
}

/// The keys that have a row in the Settings window.
#[must_use]
pub fn terminal_row_keys() -> Vec<&'static str> {
    let platform = Platform::current();
    described(platform)
        .into_iter()
        .filter(|info| shown(info, platform))
        .map(|info| info.key)
        .collect()
}

/// The rows of the terminal's settings with nothing found on the machine yet (the `font` and
/// `profile` rows offer the bundled fonts and the first shell found).
#[must_use]
pub fn terminal_catalog() -> Vec<UiSetting> {
    terminal_catalog_with(&HostChoices::default(), &usual_terminal_settings())
}

/// The text a Terminal setting holds now, empty for none.
fn text_now(settings: &TerminalSettings, key: &str) -> String {
    match settings.get(key) {
        Some(Value::String(text)) => text,
        _ => String::new(),
    }
}

/// The rows of the terminal's settings, in the order and groups the C# form has them. The `font`
/// and `profile` rows are dropdowns of what `choices` found (`TerminalSettingsSource.Describe`
/// picks them from what there is), each keeping the value `current` holds even when it is gone.
#[must_use]
pub fn terminal_catalog_with(choices: &HostChoices, current: &TerminalSettings) -> Vec<UiSetting> {
    let platform = Platform::current();
    let mut rows = Vec::new();
    for info in described(platform).into_iter().filter(|info| shown(info, platform)) {
        let group = format!("Terminal · {}", terminal_group(info.key));
        let title = title_of(info.key);
        let row = match info.kind {
            TermKind::Flag => UiSetting::new(info.key, title, SettingKind::Flag, info.help.clone()),
            TermKind::Text => match info.key {
                "font" => {
                    let (values, labels) = font_choices(&text_now(current, "font"), choices);
                    UiSetting::new(info.key, title, SettingKind::Choice, info.help.clone())
                        .choices(values)
                        .choice_labels(labels)
                }
                "profile" => {
                    let (values, labels) = profile_choices(&text_now(current, "profile"), choices);
                    UiSetting::new(info.key, title, SettingKind::Choice, info.help.clone())
                        .choices(values)
                        .choice_labels(labels)
                }
                _ => UiSetting::new(info.key, title, SettingKind::Text, info.help.clone()),
            },
            TermKind::Choice => UiSetting::new(info.key, title, SettingKind::Choice, info.help.clone())
                .choices(info.choices.clone().unwrap_or_default()),
            TermKind::List => UiSetting::new(info.key, title, SettingKind::List, info.help.clone()),
            TermKind::Whole => UiSetting::new(info.key, title, SettingKind::Whole, info.help.clone())
                .range(info.least, info.most),
            TermKind::Number => {
                let slides = info.most > info.least && info.most - info.least <= SLIDES_UP_TO;
                let mut row = UiSetting::new(info.key, title, SettingKind::Number, info.help.clone())
                    .range(info.least, info.most)
                    .step(if slides {
                        (info.most - info.least) / SLIDER_STEPS
                    } else {
                        0.01
                    });
                if slides {
                    row = row.slider();
                }
                if info.key.ends_with("_glide") || info.key.ends_with("_time") {
                    row = row.unit("s");
                }
                row
            }
        };
        rows.push(row.group(group).keywords("terminal"));
    }
    rows
}

/// `horizon_ui::settings::SettingsSource` over the terminal settings held by a shared
/// [`HexSettings`]. A change lands in the store at once (the host applies it to the terminal when
/// it sees the panel's `SettingChanged`) and is saved with the rest of the settings.
pub struct TerminalSettingsSource {
    settings: Rc<RefCell<HexSettings>>,
    catalog: Vec<UiSetting>,
    usual: TerminalSettings,
    /// The `version` of what the machine offered when the catalog was built.
    choices_version: u32,
    pub on_notice: Option<Box<dyn FnMut(SettingsChangeNotice)>>,
}

impl TerminalSettingsSource {
    /// Builds the rows from what the machine is known to offer (nothing is looked for here; the
    /// window starts the font scan and the shell discovery when it is shown, see
    /// [`super::choices::host_choices`]).
    pub fn new(settings: Rc<RefCell<HexSettings>>) -> Self {
        let choices = known_choices();
        let catalog = terminal_catalog_with(&choices, &settings.borrow().terminal);
        Self {
            settings,
            catalog,
            usual: usual_terminal_settings(),
            choices_version: choices.version,
            on_notice: None,
        }
    }

    /// The `version` of the machine's choices the rows were built from.
    pub fn choices_version(&self) -> u32 {
        self.choices_version
    }

    fn emit(&mut self, key: &str, value: Option<Value>) {
        if let Some(callback) = self.on_notice.as_mut() {
            callback(SettingsChangeNotice::Applied {
                key: key.to_owned(),
                scope: SettingsScope::User,
                value,
            });
        }
    }
}

fn same(a: &Option<Value>, b: &Option<Value>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => horizon_hidl::write_value(a) == horizon_hidl::write_value(b),
        (None, None) => true,
        _ => false,
    }
}

impl SettingsSource for TerminalSettingsSource {
    fn section(&self) -> &str {
        SettingsSections::TERMINAL
    }

    fn settings(&self) -> &[UiSetting] {
        &self.catalog
    }

    fn get(&self, key: &str) -> Option<Value> {
        self.settings.borrow().terminal.get(key)
    }

    fn is_modified(&self, key: &str) -> bool {
        !same(&self.settings.borrow().terminal.get(key), &self.usual.get(key))
    }

    fn set(&mut self, key: &str, value: Value) {
        let changed = {
            let mut settings = self.settings.borrow_mut();
            let before = settings.terminal.get(key);
            if !settings.terminal.set(key, value) {
                return;
            }
            !same(&before, &settings.terminal.get(key))
        };
        if changed {
            let now = self.settings.borrow().terminal.get(key);
            self.emit(key, now);
        }
    }

    fn reset(&mut self, key: &str) {
        if let Some(usual) = self.usual.get(key) {
            self.set(key, usual);
        }
    }

    fn default_value(&self, key: &str) -> Option<Value> {
        self.usual.get(key)
    }

    fn reload(&mut self) -> bool {
        false
    }
}

/// The `terminal` section as it is written: the keys the file already had (the ones this window
/// shows with their current value, every other kept exactly as read), then each shown setting
/// that now differs from its default. `None` when there is nothing to say and the file said
/// nothing, so a file without the section stays without it.
#[must_use]
pub fn terminal_entries_for_write(
    settings: &HexSettings,
) -> Option<Vec<(String, Value, Option<String>)>> {
    let platform = Platform::current();
    let info = described(platform);
    let shown_keys: HashSet<&str> = info
        .iter()
        .filter(|i| shown(i, platform))
        .map(|i| i.key)
        .collect();
    let help_of = |key: &str| {
        info.iter()
            .find(|i| i.key == key)
            .map(|i| i.help.clone())
            .filter(|help| !help.is_empty())
    };
    let usual = usual_terminal_settings();

    let mut entries: Vec<(String, Value, Option<String>)> = Vec::new();
    let mut seen: HashSet<&str> = HashSet::new();
    for (key, original) in &settings.terminal_file {
        if shown_keys.contains(key.as_str()) {
            let value = settings.terminal.get(key).unwrap_or_else(|| original.clone());
            entries.push((key.clone(), value, None));
            seen.insert(key.as_str());
        } else {
            entries.push((key.clone(), original.clone(), None));
        }
    }
    for setting in &info {
        if !shown_keys.contains(setting.key) || seen.contains(setting.key) {
            continue;
        }
        let now = settings.terminal.get(setting.key);
        if !same(&now, &usual.get(setting.key)) {
            if let Some(value) = now {
                entries.push((setting.key.to_owned(), value, help_of(setting.key)));
            }
        }
    }
    if entries.is_empty() { None } else { Some(entries) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_has_the_terminal_rows_in_their_groups() {
        let rows = terminal_catalog();
        assert!(rows.iter().any(|r| r.key == "scrollback" && r.group == "Terminal · Scrollback"));
        assert!(rows.iter().any(|r| r.key == "bell" && r.kind == SettingKind::Choice));
        assert!(rows.iter().all(|r| !HIDDEN.contains(&r.key.as_str())));
    }

    #[test]
    fn a_default_store_writes_no_section() {
        assert!(terminal_entries_for_write(&HexSettings::default()).is_none());
    }

    #[test]
    fn a_changed_setting_is_written_and_an_unknown_key_is_kept() {
        let mut settings = HexSettings::default();
        settings.terminal_file = vec![("mystery".to_owned(), Value::Bool(true))];
        settings.terminal.set("scrollback", Value::Number(1234.0));
        let entries = terminal_entries_for_write(&settings).expect("section");
        assert!(entries.iter().any(|(k, v, _)| k == "mystery" && *v == Value::Bool(true)));
        assert!(entries.iter().any(|(k, v, _)| k == "scrollback" && *v == Value::Number(1234.0)));
    }
}
