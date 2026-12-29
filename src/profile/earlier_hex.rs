//! The settings of the Hex up to 4.0.9, which was another program, for somebody who had only that one until now.
//!
//! Both write the same kind of file, and most settings have kept their name and what they mean. Each is taken on its own, so one that
//! can't be read costs nobody the rest. Keys of services, chats and extensions stay where they are, and nothing in the old folder changes.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use horizon_hidl::Value;
use horizon_ui::settings::{DiskStorage, OnMalformed, SettingsSections, SettingsStorage};

use super::first_start::NOTE;
use crate::settings::{
    APPEARANCE_VERSION_KEY, HexSettings, LEGACY_FILE, PREDICTION_API_KEY, SESSION_FILE, SETTINGS_FILE,
    appearance_migration, is_known, is_usual,
};

/// The installer names the folder of the earlier Hex here, as it can be anywhere.
const NAMED: &str = "HEXRS_EARLIER";

/// They have the same name here, but mean something that isn't taken along: keys, chats, extensions, what was trusted, and what was
/// found when there was last a look for updates.
const LEFT_OUT: [&str; 13] = [
    PREDICTION_API_KEY,
    "agent_data_folder",
    "agents_list_folds",
    "catalog_extensions",
    "disabled_extensions",
    "extension_catalog",
    "extension_settings",
    "extension_sources",
    "extensions_checked",
    "language_server_latest",
    "language_server_skipped",
    "language_servers_checked",
    "workspace_trust",
];

type Entries = Vec<(String, Value, Option<String>)>;

/// The folder of the earlier Hex, if there is one.
pub(super) fn folder() -> Option<PathBuf> {
    let variable = |name: &str| std::env::var_os(name).filter(|value| !value.is_empty()).map(PathBuf::from);
    let usual = || variable("LOCALAPPDATA").filter(|_| cfg!(windows)).map(|folder| folder.join("Programs").join("Hex"));
    variable(NAMED).or_else(usual).filter(|folder| folder.is_dir())
}

/// Writes the settings of the earlier Hex in `from` into `to`, the folder of this one, and says whether there were any. If this one was
/// used already or has taken some along before, nothing happens.
pub(super) fn take_settings(from: &Path, to: &Path) -> io::Result<bool> {
    let target = to.join(SETTINGS_FILE);
    if [SETTINGS_FILE, SESSION_FILE, NOTE].iter().any(|name| to.join(name).exists()) {
        return Ok(false);
    }
    // The old place of the file, beside the program, counts only without the new one.
    let read = |path: PathBuf| fs::read(path).ok().map(|bytes| String::from_utf8_lossy(&bytes).into_owned());
    let sections = match (read(from.join("settings").join(SETTINGS_FILE)), read(from.join(LEGACY_FILE))) {
        (Some(text), _) => sections_of(&text, from),
        (None, Some(text)) => {
            let (editor, _) = SettingsSections::read_some_text(&text);
            vec![(SettingsSections::EDITOR, editor_settings(editor, from))]
        }
        (None, None) => return Ok(false),
    };
    if sections.iter().all(|(_, entries)| entries.is_empty()) {
        return Ok(false);
    }
    fs::create_dir_all(to)?;
    let text = SettingsSections::try_write_with(&DiskStorage, None, &sections, &|_, _| None, OnMalformed::Refuse)?;
    DiskStorage.write(&target, &text)?;
    let note = format!("Settings of the previous Hex version were imported from {} on first start.\nThat folder was not changed. Hex no longer reads it.\n", from.display());
    fs::write(to.join(NOTE), note)?;
    Ok(true)
}

fn sections_of(text: &str, from: &Path) -> Vec<(&'static str, Entries)> {
    // Of a file with a mistake everything counts that can be read.
    let (all, _) = SettingsSections::read_some_text(text);
    let terminal = SettingsSections::section(&all, SettingsSections::TERMINAL);
    let is_ours = |name: &str| horizon_terminal::settings::is_key(name);
    let terminal = terminal.into_iter().filter(|(name, _)| is_ours(name)).filter_map(|(name, value)| Some((name, outside(value, from)?, None)));
    vec![
        (SettingsSections::TERMINAL, terminal.collect()),
        (SettingsSections::EDITOR, editor_settings(SettingsSections::section(&all, SettingsSections::EDITOR), from)),
    ]
}

fn editor_settings(old: Vec<(String, Value)>, from: &Path) -> Entries {
    let wanted = |name: &str| is_known(name) && !LEFT_OUT.contains(&name);
    let mut entries = Entries::new();
    for (name, value) in old {
        if wanted(&name)
            && !entries.iter().any(|(own, ..)| *own == name)
            && let Some(value) = outside(value, from).and_then(|value| understood(&name, value))
        {
            entries.push((name, value, None));
        }
    }
    entries
}

/// The value as this Hex reads it, within the limits it has here. Nothing if it can't be read, or if it is the usual one anyway.
fn understood(name: &str, value: Value) -> Option<Value> {
    // These were renamed long ago. Hex does the rest itself when it reads the file.
    if name == APPEARANCE_VERSION_KEY || appearance_migration::renamed_to(name).is_some() {
        return Some(value);
    }
    let written = horizon_hidl::write_value(&value);
    let mut settings = HexSettings::default();
    settings.try_apply(name, value);
    let read = settings.value_of(name)?;
    // What is usual for light and dark differs between systems, so this one is kept if somebody chose it.
    let chosen = name == "theme_mode" && horizon_hidl::write_value(&read) == written;
    (chosen || !is_usual(name, &read)).then_some(read)
}

/// The value without paths to files of the earlier program, which is about to be removed. Its folder `settings` stays, and with it a
/// picture that somebody has put there.
fn outside(value: Value, from: &Path) -> Option<Value> {
    let plain = |text: &str| text.replace('\\', "/").to_lowercase();
    let root = format!("{}/", plain(&from.to_string_lossy()).trim_end_matches('/'));
    let leads_into = |text: &str| plain(text).split_once(&*root).is_some_and(|(_, rest)| !rest.starts_with("settings/"));
    match value {
        Value::String(text) if leads_into(&text) => None,
        Value::Array(items) => Some(Value::Array(items.into_iter().filter_map(|item| outside(item, from)).collect())),
        Value::Object(entries) => Some(Value::Object(entries.into_iter().filter_map(|(name, value)| Some((name, outside(value, from)?))).collect())),
        other => Some(other),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::load_from;

    /// As 4.0.9 writes it, with a few things in it that this Hex can't use.
    const OLD: &str = r#"// Hex's settings for the editor (Dawn) and the terminal (Dusk), one section each.
#define dusk
#define hex_settings

let settings = {
    terminal: {
        // How many rows every terminal keeps
        scrollback: 9000,
        bell: "none",
        nobody_knows_this: 1
    },
    editor: {
        appearance_version: 2,
        theme_mode: "dark",
        tab_size: 3,
        code_zoom: 99,
        minimap: "yes",
        cursor_style: "wobbly",
        format_on_save: true,
        rulers: "80, 120",
        nobody_knows_this: true,
        edit_predictions_api_key: "protected:abcdef",
        catalog_extensions: ["tools"],
        debugger_path: "FROM/x64/debugger.exe",
        llamacpp_models: "FROM/settings/models",
        backdrop_image: "FROM/settings/sea.png",
        language_server_paths: { csharp: "FROM/data/servers/csharp.exe", rust: "C:/tools/rust-analyzer.exe" },
        files_exclude: ["**/a"]
    }
};
"#;

    fn folders(old: &str) -> (tempfile::TempDir, PathBuf, PathBuf) {
        let folder = tempfile::tempdir().expect("a folder");
        let (from, to) = (folder.path().join("Programs/Hex"), folder.path().join("HexRS"));
        fs::create_dir_all(from.join("settings")).expect("a folder");
        let text = old.replace("FROM", &from.to_string_lossy().replace('\\', "/"));
        fs::write(from.join("settings").join(SETTINGS_FILE), text).expect("a file");
        (folder, from, to)
    }

    #[test]
    fn what_both_know_is_taken_and_the_rest_costs_nobody_anything() {
        let (_folder, from, to) = folders(OLD);
        let before = fs::read(from.join("settings").join(SETTINGS_FILE)).expect("a file");
        assert!(take_settings(&from, &to).expect("it is written"));
        let loaded = load_from(&DiskStorage, &to.join(SETTINGS_FILE));
        assert!(loaded.mistake.is_none(), "{:?}", loaded.load_error);
        let settings = loaded.settings;
        assert_eq!((settings.tab_size, settings.code_zoom, settings.format_on_save), (3, 3.0, true), "a number too large is the largest");
        let usual = HexSettings::default();
        assert_eq!((settings.minimap, &settings.cursor_style), (usual.minimap, &usual.cursor_style), "what can't be read is as usual");
        assert_eq!((settings.terminal.scrollback, settings.terminal.bell.as_str()), (9000, "none"));
        assert_eq!(settings.debugger_path, "", "the file goes with the earlier Hex");
        assert!(settings.llamacpp_models.ends_with("settings/models"), "this one stays");
        assert_eq!(settings.files_exclude, ["**/a"]);
        let text = fs::read_to_string(to.join(SETTINGS_FILE)).expect("a file");
        for gone in ["nobody_knows_this", "protected", "catalog_extensions", "csharp.exe", "wobbly", "backdrop_image"] {
            assert!(!text.contains(gone), "{gone} is in\n{text}");
        }
        assert!(text.contains("rust-analyzer.exe") && text.contains("theme_mode"), "{text}");
        assert_eq!(fs::read(from.join("settings").join(SETTINGS_FILE)).expect("a file"), before, "the old file was changed");
    }

    #[test]
    fn settings_of_this_hex_win_and_it_happens_once() {
        let (_folder, from, to) = folders(OLD);
        fs::create_dir_all(&to).expect("a folder");
        // It was used, and everything was left as usual.
        fs::write(to.join(SESSION_FILE), "{}").expect("a file");
        assert!(!take_settings(&from, &to).expect("nothing to do"));
        fs::remove_file(to.join(SESSION_FILE)).expect("it is there");
        fs::write(to.join(SETTINGS_FILE), "let settings = { editor: { tab_size: 8 } };").expect("a file");
        assert!(!take_settings(&from, &to).expect("nothing to do"));
        assert!(fs::read_to_string(to.join(SETTINGS_FILE)).expect("a file").contains("tab_size: 8"));
        fs::remove_file(to.join(SETTINGS_FILE)).expect("it is there");
        assert!(take_settings(&from, &to).expect("it is written"));
        // Somebody wants to begin again with the usual ones.
        fs::remove_file(to.join(SETTINGS_FILE)).expect("it is there");
        assert!(!take_settings(&from, &to).expect("nothing to do"));
        assert!(!to.join(SETTINGS_FILE).exists());
    }

    #[test]
    fn a_damaged_file_is_never_an_error() {
        let half = &OLD[..OLD.find("rulers").expect("it is there")];
        for text in ["", "{", "let settings = 5;", "\u{0}\u{0}\u{0}", half] {
            let (_folder, from, to) = folders(text);
            let took = take_settings(&from, &to).expect("it isn't an error");
            assert_eq!(took, to.join(SETTINGS_FILE).exists(), "{text}");
            if took {
                assert!(load_from(&DiskStorage, &to.join(SETTINGS_FILE)).mistake.is_none());
            }
        }
        let folder = tempfile::tempdir().expect("a folder");
        assert!(!take_settings(&folder.path().join("nowhere"), &folder.path().join("HexRS")).expect("nothing to do"));
        assert!(!folder.path().join("HexRS").exists());
    }

    #[test]
    fn the_old_place_of_the_file_counts_without_the_new_one() {
        let (_folder, from, to) = folders(OLD);
        fs::write(from.join(LEGACY_FILE), "let settings = { tab_size: 7, minimap: false };").expect("a file");
        fs::remove_file(from.join("settings").join(SETTINGS_FILE)).expect("it is there");
        assert!(take_settings(&from, &to).expect("it is written"));
        assert_eq!(load_from(&DiskStorage, &to.join(SETTINGS_FILE)).settings.tab_size, 7);
    }
}
