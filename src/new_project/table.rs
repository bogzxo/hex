//! Which languages and project types there are. All of it is data in `table.json`, so a module or an extension can add to it, and
//! whoever makes a project without the window, such as an agent, reads the same.
//!
//! A type counts only once it is `proven`: somebody has made it, built it, run its tests and started it with F5. Until then
//! [`Table::shown`] leaves it out, and a language without any proven type as well.

use std::collections::HashSet;
use std::sync::LazyLock;

use serde::Deserialize;

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Table {
    pub languages: Vec<Language>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Language {
    pub id: String,
    pub name: String,
    /// A file of it, whose sign in the Explorer is the sign of the language. Empty for a folder without a language.
    pub file: String,
    /// What stands below its name while it has no stacks.
    pub about: String,
    /// What else it is found by.
    #[serde(default)]
    pub words: Vec<String>,
    #[serde(default)]
    pub tool: Option<Tool>,
    /// What stands at the end of its row in place of a version, where no tool is needed.
    #[serde(default)]
    pub needs: String,
    pub types: Vec<ProjectType>,
}

/// The program a language can't be built or run without.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Tool {
    pub name: String,
    pub command: String,
    /// What makes it say its version.
    #[serde(default = "says_version")]
    pub args: Vec<String>,
    /// The version that a project is written for while the program isn't there.
    pub without: String,
    /// The id of the tool or the language server whose setup gets it.
    pub setup: String,
}

fn says_version() -> Vec<String> {
    vec!["--version".to_owned()]
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Group {
    #[default]
    Plain,
    Stacks,
    /// A finished game to take apart.
    Games,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Choice {
    Namespace,
    Typing,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProjectType {
    pub id: String,
    pub name: String,
    /// A few words below its name.
    pub about: String,
    /// The same as a sentence.
    pub says: String,
    #[serde(default)]
    pub words: Vec<String>,
    #[serde(default)]
    pub group: Group,
    #[serde(default)]
    pub starts: String,
    #[serde(default)]
    pub debugs: String,
    #[serde(default)]
    pub tests: String,
    /// What is loaded from the network after the project was made, by what and from where.
    #[serde(default)]
    pub later: String,
    /// The folder below `files` that it is written from.
    #[serde(default)]
    pub files: Option<String>,
    /// The template of HIDL that it is written from.
    #[serde(default)]
    pub hidl: Option<String>,
    /// The file that is open afterwards, from the folder of the project.
    pub opens: String,
    #[serde(default)]
    pub options: Vec<Choice>,
    /// Its thumbnail, or a few letters in its place.
    #[serde(default)]
    pub shows: String,
    /// What was tried, with which versions and when. Empty as long as nobody has.
    pub proven: String,
}

static TABLE: LazyLock<Table> = LazyLock::new(|| serde_json::from_str(include_str!("table.json")).expect("table.json is whole"));

/// All there is, also what isn't proven.
#[must_use]
pub fn table() -> &'static Table {
    &TABLE
}

impl Table {
    /// What may be offered.
    #[must_use]
    pub fn shown(&self) -> Self {
        let languages = self.languages.iter().filter_map(|language| {
            let types: Vec<_> = language.types.iter().filter(|one| !one.proven.is_empty()).cloned().collect();
            (!types.is_empty()).then(|| Language { types, ..language.clone() })
        });
        Self { languages: languages.collect() }
    }

    #[must_use]
    pub fn language(&self, id: &str) -> Option<&Language> {
        self.languages.iter().find(|language| language.id == id)
    }

    #[must_use]
    pub fn find(&self, language: &str, id: &str) -> Option<&ProjectType> {
        self.language(language)?.types.iter().find(|one| one.id == id)
    }

    /// The languages in the order they are listed: those used `last` first, then HIDL, then the others by name, and the folder
    /// without a language at the end. The number says how many were used last.
    #[must_use]
    pub fn in_order(&self, last: &[String]) -> (Vec<&Language>, usize) {
        let mut seen = HashSet::new();
        let mut order: Vec<_> = last.iter().filter_map(|id| self.language(id)).filter(|one| seen.insert(one.id.as_str())).collect();
        let used = order.len();
        let mut others: Vec<_> = self.languages.iter().filter(|one| !seen.contains(one.id.as_str())).collect();
        others.sort_by_key(|one| (one.file.is_empty(), one.id != "hidl", one.name.to_lowercase()));
        order.extend(others);
        (order, used)
    }
}

impl Language {
    /// What stands below its name: the stacks people know it for, or what it is for.
    #[must_use]
    pub fn known_for(&self) -> String {
        const NAMED: usize = 3;
        let stacks: Vec<_> = self.types.iter().filter(|one| one.group == Group::Stacks).map(|one| one.name.as_str()).collect();
        match stacks.len() {
            0 => self.about.clone(),
            count if count <= NAMED => stacks.join(", "),
            count => format!("{}, {} more", stacks[..NAMED].join(", "), count - NAMED),
        }
    }
}
