//! The terminal's preferences in Hex's Settings window.
//!
//! Port of C# `TerminalSettingsSource` and `TerminalSettingsForm`: every setting Horizon's
//! [`TerminalSettings`] describes becomes a row under `Terminal · <group>`, read and written
//! through the real store ([`HexSettings::terminal`]) and saved in the `terminal` section of the
//! user's `settings.hor` next to the editor section.
//!
//! * Rows that belong to Dusk's own window (`theme`, `scale`, `quake_key`) are not shown; their
//!   values in the file are kept as they are, like every key this port doesn't know.
//! * Windows-only rows (`wsl`) are shown only on Windows.
//! * Nothing here touches the disk or the terminal widget: the host applies the settings it reads
//!   (`TerminalTabs::apply_settings`) after a change.

use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;

use horizon_hidl::Value;
use horizon_terminal::settings::{
    Platform, SettingKind as TermKind, TerminalSettingInfo, TerminalSettings, described,
};
use horizon_ui::settings::{SettingKind, SettingsSections, SettingsSource, UiSetting};

use super::choices::{HostChoices, font_choices, known_choices, profile_choices};
use super::model::{HexSettings, USUAL_TERMINAL_THEME};
use crate::theme::TERMINAL_PX;

/// Settings of the terminal's own window, and of its own command line in place of the one of a shell. Hex has neither.
const HIDDEN: &[&str] = &["theme", "scale", "quake_key", "history", "history_size"];

/// The terminal settings with Hex's defaults (nothing read, nothing on disk).
#[must_use]
pub fn usual_terminal_settings() -> TerminalSettings {
    let mut usual = TerminalSettings::with_theme_defaults(Platform::current(), USUAL_TERMINAL_THEME, true);
    // The terminal is written in the font of code.
    usual.font.clear();
    usual
}

/// The group (section of the window) of a terminal setting, `Group` of `TerminalSettingsForm`.
#[must_use]
pub fn terminal_group(key: &str) -> &'static str {
    match key {
        "theme" | "scale" | "font" | "text_scale" | "line_spacing" | "terminal_minimap" => "Display",
        "animations" | "animation_time" | "cursor_glide" => "Animation",
        "profile" | "wsl" | "close_on_exit" | "start_in" | "shell_integration" => "Shell",
        "highlight_line" | "plain_profiles" | "completion" | "completion_tools"
        | "highlight_output" => "Highlighting",
        "copy_on_select" | "right_click_paste" | "multi_line_paste_warning" | "bell" | "clipboard_write"
        | "quake_key" => "Input and Bell",
        "scrollback" | "restore_sessions" => "Scrollback",
        _ => "Plugins",
    }
}

/// What a setting is called here and what it does. Horizon describes them for a terminal in a window of its own.
fn words_of(info: &TerminalSettingInfo) -> (&str, &str) {
    match info.key {
        "profile" => ("Default Shell", "What a new terminal starts with."),
        "font" => ("Font", "Only fonts whose letters are all equally wide."),
        "text_scale" => ("Font Size", "The size of text in the terminal. 15 px is usual."),
        "line_spacing" => ("Line Spacing", "How far the rows are apart. At 1 they are as close as the font allows."),
        "terminal_minimap" => ("Minimap", "All of a terminal in small at its right, with a mark for each command."),
        "scrollback" => ("Scrollback", "How much of what ran off the top can still be scrolled to."),
        "restore_sessions" => ("Restore Sessions", "The terminals that were open come back when Hex starts."),
        "animations" => ("Animations", "Tabs and splits slide to their places."),
        "animation_time" => ("Animation Time", "How long that takes."),
        "cursor_glide" => ("Smooth Cursor Movement", "How long the cursor takes to slide to another place. At 0 ms it jumps."),
        "wsl" => ("WSL Shells", "Every Linux that WSL has on this computer is offered for new terminals."),
        "close_on_exit" => (
            "Close on Exit",
            "A terminal closes when its shell ends. After an error it stays, and Enter starts the shell again.",
        ),
        "start_in" => ("Start In", "The folder in which a new terminal starts."),
        "shell_integration" => (
            "Shell Integration",
            "Hex knows where each command begins and whether it failed. Nothing is written into your profile.",
        ),
        "highlight_line" => (
            "Highlight Commands",
            "What you type gets colors. A command that exists is green, and one that doesn't is red.",
        ),
        "plain_profiles" => (
            "Shells Without Highlighting",
            if cfg!(windows) { "The shells that are left alone, for instance pwsh or wsl:Ubuntu." } else { "The shells that are left alone, for instance zsh." },
        ),
        "completion" => (
            "Suggest Commands",
            if cfg!(windows) {
                "In cmd and bash you see the files and commands that fit while you type. Tab takes one."
            } else {
                "In bash and zsh you see the files and commands that fit while you type. Tab takes one."
            },
        ),
        "completion_tools" => ("Tools to Ask", "Hex runs these programs with --help to suggest their commands and flags."),
        "highlight_output" => ("Highlight Output", "Paths, errors and numbers get colors where a program writes without any."),
        "copy_on_select" => ("Copy on Select", "What you select is copied at once."),
        "right_click_paste" => ("Paste With a Right Click", "While something is selected, a right click copies that."),
        "multi_line_paste_warning" => (
            "Ask Before Pasting Several Lines",
            "Some shells run every line at once, before you can look at it.",
        ),
        "bell" => ("Bell", "What happens when a program rings."),
        "clipboard_write" => (
            "Let Programs Set the Clipboard",
            "Useful for vim on another computer. A harmful program could put something there too.",
        ),
        key => (key, &info.help),
    }
}

/// What the choices of a setting are called here.
fn choice_names(key: &str) -> &'static [&'static str] {
    match key {
        "start_in" => &["The Project", "The File in the Editor"],
        "bell" => &["Flash", "Sound", "Nothing"],
        _ => &[],
    }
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
        let (title, help) = words_of(&info);
        let plain = |kind| UiSetting::new(info.key, title, kind, help);
        let picked = |(values, labels): (Vec<String>, Vec<String>)| plain(SettingKind::Choice).choices(values).choice_labels(labels);
        let row = match info.kind {
            TermKind::Flag => plain(SettingKind::Flag),
            TermKind::Text if info.key == "font" => picked(font_choices(&text_now(current, "font"), choices)),
            TermKind::Text if info.key == "profile" => picked(profile_choices(&text_now(current, "profile"), choices)),
            TermKind::Text => plain(SettingKind::Text),
            TermKind::Choice => {
                let names = choice_names(info.key).iter().copied();
                plain(SettingKind::Choice).choices(info.choices.clone().unwrap_or_default()).choice_labels(names)
            }
            TermKind::List => plain(SettingKind::List),
            TermKind::Whole => plain(SettingKind::Whole).range(info.least, info.most),
            TermKind::Number if info.key == "text_scale" => {
                plain(SettingKind::Number).range(info.least, info.most).step(0.5 / TERMINAL_PX).shown(TERMINAL_PX, "px")
            }
            TermKind::Number if info.key == "line_spacing" => {
                plain(SettingKind::Number).range(info.least, info.most).step(0.05).unit("\u{d7}")
            }
            // All others are times in seconds.
            TermKind::Number => plain(SettingKind::Number).range(info.least, info.most).step(0.01).shown(1000.0, "ms"),
        };
        let row = if info.key == "scrollback" { row.unit("lines") } else { row };
        let row = match info.key {
            "animation_time" => row.depends_on("animations"),
            "plain_profiles" => row.depends_on("highlight_line"),
            // These are run.
            "completion_tools" => row.depends_on("completion").stays_here(),
            _ => row,
        };
        rows.push(row.group(group).keywords("terminal"));
    }
    rows
}

/// `horizon_ui::settings::SettingsSource` over the terminal settings held by a shared
/// [`HexSettings`]. A change lands in the store at once, the host applies it to the terminal when
/// it sees the panel's `SettingChanged`, and it is saved with the rest of the settings.
pub struct TerminalSettingsSource {
    settings: Rc<RefCell<HexSettings>>,
    catalog: Vec<UiSetting>,
    usual: TerminalSettings,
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
        self.settings.borrow_mut().terminal.set(key, value);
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
            .map(|i| words_of(i).1.to_owned())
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
