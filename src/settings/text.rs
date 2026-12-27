//! What Hex says, out of a file of texts (`Assets/hex/localisation/en-gb.hor` in C#, `HexText`).
//!
//! The file is `let strings = { ... };`: a string per key, nested objects for dotted keys
//! (`keys.reset_done`), a list of strings for a text of several lines. A name in braces
//! (`{command}`) is filled in by the code asking.
//!
//! Every text has its English wording in the code that says it, so a Hex without the file (or
//! with a file that does not read, or lacks a key) says exactly what it always said; the file
//! only replaces what it has. [`load_texts`] reads a file of the user's or the install's and
//! [`said`] asks for a text. Nothing here reads a file unless told to.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::{Arc, RwLock};

use horizon_hidl::{Value, run_with_host};
use horizon_ui::settings::SettingsStorage;

/// Every text by its dotted key.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HexText {
    strings: BTreeMap<String, String>,
}

impl HexText {
    /// Reads the text of a strings file. `Err` says why it did not read.
    pub fn parse(text: &str) -> Result<Self, String> {
        let globals = run_with_host(text, |name, _| Err(format!("a strings file can't call {name}")))
            .map_err(|e| e.to_string())?;
        let Some((_, Value::Object(entries))) = globals.iter().find(|(name, _)| name == "strings")
        else {
            return Err("a strings file must declare `let strings = { ... };`".to_owned());
        };
        let mut strings = BTreeMap::new();
        flatten("", entries, &mut strings);
        Ok(Self { strings })
    }

    /// A text by its key (`keys.reset_done`).
    pub fn get(&self, key: &str) -> Option<&str> {
        self.strings.get(key).map(String::as_str)
    }

    /// How many texts there are.
    pub fn len(&self) -> usize {
        self.strings.len()
    }

    pub fn is_empty(&self) -> bool {
        self.strings.is_empty()
    }
}

fn flatten(prefix: &str, entries: &[(String, Value)], into: &mut BTreeMap<String, String>) {
    for (name, value) in entries {
        let key = if prefix.is_empty() {
            name.clone()
        } else {
            format!("{prefix}.{name}")
        };
        match value {
            Value::String(text) => {
                into.insert(key, text.clone());
            }
            Value::Object(inside) => flatten(&key, inside, into),
            // A list of strings is the lines of one text.
            Value::Array(lines) => {
                let lines: Vec<&str> = lines
                    .iter()
                    .filter_map(|line| match line {
                        Value::String(text) => Some(text.as_str()),
                        _ => None,
                    })
                    .collect();
                into.insert(key, lines.join("\n"));
            }
            _ => {}
        }
    }
}

/// Puts each `{name}` of `template` as `filled` says, and leaves a name nobody filled as it is.
#[must_use]
pub fn fill(template: &str, filled: &[(&str, &str)]) -> String {
    let mut text = template.to_owned();
    for (name, value) in filled {
        text = text.replace(&format!("{{{name}}}"), value);
    }
    text
}

static TEXTS: RwLock<Option<Arc<HexText>>> = RwLock::new(None);

/// Makes `texts` the ones [`said`] asks.
pub fn install_texts(texts: HexText) {
    if let Ok(mut slot) = TEXTS.write() {
        *slot = Some(Arc::new(texts));
    }
}

/// Reads the file at `path` through `storage` and installs it. `Ok(false)` when there is no such
/// file (the English in the code is said); `Err` says why one did not read (the texts there were
/// stay).
pub fn load_texts(storage: &dyn SettingsStorage, path: &Path) -> Result<bool, String> {
    if !storage.exists(path) {
        return Ok(false);
    }
    let text = storage.read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let texts = HexText::parse(&text).map_err(|e| format!("{}: {e}", path.display()))?;
    install_texts(texts);
    Ok(true)
}

/// What Hex says for `key` with the names in braces filled in: the installed file's text, or
/// `english` (written the same way) when there is none for it.
#[must_use]
pub fn said(key: &str, english: &str, filled: &[(&str, &str)]) -> String {
    let installed = TEXTS.read().ok().and_then(|slot| slot.clone());
    let template = installed.as_deref().and_then(|texts| texts.get(key));
    fill(template.unwrap_or(english), filled)
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: &str = r#"
        let strings = {
            keys: {
                now: "{command} is now {key}",
                fixed: ["- one", "- two"]
            },
            window: { title: "HexRS" }
        };
    "#;

    #[test]
    fn dotted_keys_and_lists_read() {
        let texts = HexText::parse(FILE).expect("reads");
        assert_eq!(texts.get("keys.now"), Some("{command} is now {key}"));
        assert_eq!(texts.get("keys.fixed"), Some("- one\n- two"));
        assert_eq!(texts.get("window.title"), Some("HexRS"));
        assert_eq!(texts.get("keys.nothing"), None);
        assert_eq!(texts.len(), 3);
    }

    #[test]
    fn a_file_without_strings_does_not_read() {
        assert!(HexText::parse("let other = 1;").is_err());
    }

    #[test]
    fn names_in_braces_are_filled_and_unknown_ones_stay() {
        assert_eq!(
            fill("{command} is now {key} {more}", &[("command", "Save"), ("key", "Ctrl+S")]),
            "Save is now Ctrl+S {more}"
        );
    }

    #[test]
    fn the_english_is_said_without_a_file_for_the_key() {
        assert_eq!(
            said("no.such.key.in.any.file", "{a} and {b}", &[("a", "1"), ("b", "2")]),
            "1 and 2"
        );
    }
}
