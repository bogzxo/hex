//! What a project is called, and the plain word that is made from it for its folder, its files and its code.
//!
//! A person names a project as they like. The name stands as a text in the files and in the title of the window. Folders of build
//! tools, namespaces and packages take less, so they get a word of their own. HIDL makes the word, so that `hidl new` and Hex give a
//! project the same one.

use hidl_compiler::packages::naming::{is_device, words_in};
pub use hidl_compiler::packages::naming::{word_in, word_of, wrong_name};

/// Why `word` can't be the name of the folder and of what is in the code.
#[must_use]
pub fn wrong_word(word: &str) -> Option<String> {
    let is_plain = word.contains(|c: char| c.is_ascii_alphanumeric()) && word.chars().all(|c| c.is_ascii_alphanumeric() || "-_".contains(c));
    if !is_plain {
        return Some("Identifiers can only contain a\u{2013}z, digits, - and _".to_owned());
    }
    is_device(word).then(|| format!("{word} is a reserved name in Windows"))
}

/// Names that a language, its library or its build tool keeps for itself, or that the templates use.
const TAKEN: &[&str] = &[
    "abstract", "alignas", "all", "as", "assert", "async", "auto", "aux", "await", "base", "bool", "break", "build", "byte", "case",
    "catch", "char", "class", "clean", "con", "console", "const", "continue", "core", "crate", "def", "default", "deps", "do",
    "double", "dyn", "else", "enum", "examples", "extern", "false", "final", "float", "fn", "for", "func", "go", "goto", "greeting",
    "help", "hex", "if", "impl", "import", "in", "incremental", "install", "int", "interface", "is", "java", "let", "long", "loop", "main",
    "match", "microsoft", "mod", "module", "move", "mut", "namespace", "new", "nil", "none", "nul", "null", "object", "operator",
    "override", "package", "private", "prn", "proc", "program", "public", "ref", "return", "self", "short", "signed", "sizeof",
    "static", "std", "string", "struct", "super", "switch", "system", "template", "test", "tests", "this", "throw", "trait", "true",
    "try", "type", "typeof", "union", "unsafe", "unsigned", "use", "using", "var", "virtual", "void", "volatile", "where", "while",
    "xunit", "yield",
];

/// `my first game` as the languages write it, for the places in a template that ask for it.
pub(super) struct Names {
    name: String,
    words: Vec<String>,
}

impl Names {
    /// `word` is what somebody wrote for the files and the code. Without one it is made from the name.
    pub fn of(name: &str, word: &str) -> Self {
        let mut words = if word.trim().is_empty() { words_in(&word_of(name)) } else { words_in(word) };
        if words.is_empty() {
            words = words_in(&word_of(""));
        }
        let starts_right = words[0].starts_with(|c: char| c.is_ascii_alphabetic());
        if !starts_right || words.len() == 1 && TAKEN.contains(&words[0].as_str()) {
            words.insert(0, "my".to_owned());
        }
        Self { name: name.trim().to_owned(), words }
    }

    pub fn pascal(&self) -> String {
        self.words.iter().map(|word| word[..1].to_ascii_uppercase() + &word[1..]).collect()
    }

    fn get(&self, what: &str, tool_version: &str) -> Option<String> {
        Some(match what {
            "name" => self.name.clone(),
            // Extension manifests use `name` as the HIDL package name, which must not collide with the built-in `hex` library.
            "package" => if self.name == "hex" { self.words.join("_") } else { self.name.clone() },
            // In a page. Nothing else that means something there can be in a name.
            "html" => self.name.replace('&', "&amp;"),
            "kebab" => self.words.join("-"),
            "ident" => self.words.join("_"),
            "flat" => self.words.concat(),
            "pascal" => self.pascal(),
            // As a text in code and in JSON.
            "json" => serde_json::Value::from(self.name.as_str()).to_string(),
            "tool_version" => tool_version.to_owned(),
            "python" => crate::tools::python::program().to_owned(),
            "venv_python" => if cfg!(windows) { ".venv\\Scripts\\python.exe" } else { ".venv/bin/python" }.to_owned(),
            _ => return None,
        })
    }

    /// `text` with what belongs between its double braces.
    pub fn fill(&self, text: &str, tool_version: &str) -> String {
        let mut parts = text.split("{{");
        let mut out = parts.next().unwrap_or_default().to_owned();
        for part in parts {
            let given = part.split_once("}}").and_then(|(what, rest)| Some((self.get(what, tool_version)?, rest)));
            match given {
                Some((given, rest)) => out.extend([given.as_str(), rest]),
                None => out.extend(["{{", part]),
            }
        }
        out
    }
}

/// The namespace that a project of HIDL gets from its name and its word.
#[must_use]
pub fn namespace_of(name: &str, word: &str) -> String {
    Names::of(name, word).pascal()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_of_any_kind_has_a_word_for_files_and_code() {
        for (name, word, namespace, package) in [
            ("yard", "yard", "Yard", "yard"),
            ("my_project", "my_project", "MyProject", "my-project"),
            ("Ada's Yard", "AdasYard", "AdasYard", "adas-yard"),
            ("Ada\u{2019}s Yard", "AdasYard", "AdasYard", "adas-yard"),
            ("My First Game", "MyFirstGame", "MyFirstGame", "my-first-game"),
            ("Café Solstice", "CafeSolstice", "CafeSolstice", "cafe-solstice"),
            ("日本の庭", "MyProject", "MyProject", "my-project"),
            ("日本 Garden", "Garden", "Garden", "garden"),
            ("Straße & Øresund", "StrasseOresund", "StrasseOresund", "strasse-oresund"),
            ("TideTable", "TideTable", "TideTable", "tide-table"),
            ("2048", "2048", "My2048", "my-2048"),
            ("con", "MyCon", "MyCon", "my-con"),
            ("COM1", "MyCom1", "MyCom1", "my-com1"),
            ("class", "class", "MyClass", "my-class"),
            ("...", "MyProject", "MyProject", "my-project"),
        ] {
            assert_eq!(wrong_name(name), None, "{name}");
            assert_eq!(word_of(name), word, "{name}");
            assert_eq!(wrong_word(word), None, "{name}");
            for given in ["", word] {
                let names = Names::of(name, given);
                assert_eq!((names.pascal().as_str(), names.fill("{{kebab}}", "").as_str()), (namespace, package), "{name} with {given:?}");
            }
        }
        // Somebody wrote another word for it.
        assert_eq!(namespace_of("日本の庭", "NihonNiwa"), "NihonNiwa");
        assert_eq!(Names::of("Ada's Yard", "yard-1").fill("{{ident}} is {{name}}", ""), "yard_1 is Ada's Yard");
    }

    #[test]
    fn only_what_no_file_system_takes_is_refused() {
        for name in ["", "  ", "a/b", "a:b", "what?", "\"Yard\"", "a\tb", "<Co>"] {
            assert!(wrong_name(name).is_some(), "{name:?}");
        }
        for word in ["", "Ada's", "a b", "caf\u{e9}", "nul", "LPT4", "--"] {
            assert!(wrong_word(word).is_some(), "{word:?}");
        }
    }
}
