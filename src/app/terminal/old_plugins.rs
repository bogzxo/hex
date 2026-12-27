//! Plugins of the terminal don't exist any more, an extension of Hex does what they did. Somebody
//! who has some is told once, and their folder stays as it is.

use std::path::{Path, PathBuf};

/// Where Hex looked for them, below its data. It wrote [`OWN`] into the second one itself.
const FOLDERS: [&str; 2] = ["terminal/plugins", "dusk/plugins"];
const OWN: [&str; 2] = ["themes", "window"];
/// Is there once it was said, beside the terminal's `keys.hor`.
const SAID: &str = "terminal/plugins_said.txt";

/// What to say about the plugins somebody has below `data`, nothing if there are none or if it was
/// said before.
pub(super) fn news(data: &Path) -> Option<String> {
    let said = data.join(SAID);
    if said.exists() {
        return None;
    }
    let found: Vec<(PathBuf, Vec<String>)> = FOLDERS
        .iter()
        .map(|folder| (data.join(folder), plugins_in(&data.join(folder), folder.starts_with("dusk"))))
        .filter(|(_, names)| !names.is_empty())
        .collect();
    if found.is_empty() {
        return None;
    }
    let names: Vec<&str> = found.iter().flat_map(|(_, names)| names).map(String::as_str).collect();
    let folders: Vec<String> = found.iter().map(|(folder, _)| folder.display().to_string()).collect();
    let text = format!(
        "The terminal doesn't run plugins any more, an extension of HexRS can do what they did. Yours ({}) are still in {}. \
         Help > Writing an Extension says how one is made.",
        names.join(", "),
        folders.join(" and ")
    );
    // Said again at the next start if this can't be written.
    let _ = std::fs::create_dir_all(data.join("terminal"));
    let _ = std::fs::write(&said, format!("{text}\nHex says this once. Without this file it says it again.\n"));
    Some(text)
}

/// The names of the plugins in `folder`, without the two that were Hex's own.
fn plugins_in(folder: &Path, has_own: bool) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .flatten()
        .filter(|entry| entry.path().join("plugin.hor").is_file())
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| !(has_own && OWN.contains(&name.as_str())))
        .collect();
    names.sort_unstable();
    names
}

#[cfg(test)]
mod tests {
    use super::*;

    fn data(name: &str, plugins: &[&str]) -> PathBuf {
        let data = std::env::temp_dir().join(format!("hex-old-plugins-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&data);
        std::fs::create_dir_all(&data).expect("a folder");
        for plugin in plugins {
            std::fs::create_dir_all(data.join(plugin)).expect("a plugin's folder");
            std::fs::write(data.join(plugin).join("plugin.hor"), "let plugin = { name: \"One\" };").expect("a plugin");
        }
        data
    }

    #[test]
    fn plugins_of_somebody_are_named_once_and_stay_where_they_are() {
        let plugins = ["terminal/plugins/clock", "dusk/plugins/rain", "dusk/plugins/themes"];
        let data = data("theirs", &plugins);
        let said = news(&data).expect("two of them are not from HexRS");
        assert!(said.contains("(clock, rain)") && said.contains("Help > Writing an Extension"), "{said}");
        assert_eq!(news(&data), None, "it was said");
        for plugin in plugins {
            let text = std::fs::read_to_string(data.join(plugin).join("plugin.hor"));
            assert_eq!(text.expect("it is still there"), "let plugin = { name: \"One\" };");
        }
        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn who_only_has_what_hex_wrote_hears_nothing() {
        let data = data("own", &["dusk/plugins/themes", "dusk/plugins/window"]);
        assert_eq!(news(&data), None);
        assert!(!data.join(SAID).exists(), "a plugin that comes later is still told about");
        let _ = std::fs::remove_dir_all(&data);
    }
}
