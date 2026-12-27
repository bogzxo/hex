//! Snippets of the user and of the project, in the files VS Code writes: `snippets/python.json` for a language and
//! `snippets/*.code-snippets` for several beside the settings of Hex, and `.vscode/*.code-snippets` in a project.
//!
//! They are offered in the list of suggestions, with a language server and without one.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use chrono::{Datelike as _, Timelike as _};
use horizon::ui::commands::Choice;
use horizon::ui::snippets::{SnippetContext, SnippetTime};
use horizon_tooling::Completion;
use serde_json::Value;

use super::HexApp;
use super::dawn_extras::DawnPick;
use super::shell::ClipboardFor;
use super::tools::RequestMark;
use super::vscode_import::{read_jsonc, vscode_file};
use crate::bridge::{AppAction, CommandDescriptor};

const CONFIGURE: &str = "snippets.configure";
const INSERT: &str = "snippets.insert";
const SURROUND: &str = "snippets.surround";
/// The variable for the text that is selected. A snippet with it can be put around something.
const SELECTED: &str = "TM_SELECTED_TEXT";
const CLIPBOARD: &str = "CLIPBOARD";
/// What can be put around a text without snippets of one's own.
const OWN: &str = include_str!("../../assets/snippets/surround.code-snippets");
/// How long after a look at the folders they are looked at again, when a list is asked for.
const LOOKS_AGAIN: Duration = Duration::from_secs(2);
const SEVERAL: &str = "code-snippets";

#[derive(Debug, Clone, PartialEq)]
struct Snippet {
    /// The words it is found by. Without one it is only in the lists.
    prefixes: Vec<String>,
    name: String,
    about: String,
    body: String,
    /// The languages it is for, all when it names none.
    scope: Vec<String>,
}

#[derive(Debug, Default)]
pub(super) struct SnippetsState {
    files: BTreeMap<PathBuf, (Option<SystemTime>, Vec<Snippet>)>,
    looked: Option<Instant>,
    /// What is wrong with a file, said once for each time it is saved.
    wrong: Option<String>,
    /// The text of the clipboard when a snippet with it was last offered, and the snippet that waits for it.
    clipboard: Option<String>,
    waits: Option<String>,
}

/// The clock of the computer.
fn local_time() -> SnippetTime {
    let now = chrono::Local::now();
    SnippetTime {
        year: now.year(),
        month: now.month(),
        day: now.day(),
        weekday: now.weekday().num_days_from_sunday(),
        hour: now.hour(),
        minute: now.minute(),
        second: now.second(),
        unix: now.timestamp(),
        ahead: now.offset().local_minus_utc() / 60,
    }
}

/// The snippets of one file. For `python.json` the language is the name of the file.
fn read_snippets(path: &Path, text: &str) -> Result<Vec<Snippet>, String> {
    let of_one = path.extension().is_none_or(|end| end != SEVERAL);
    let language = path.file_stem().map(|stem| stem.to_string_lossy().to_lowercase());
    let Value::Object(entries) = read_jsonc(text)? else {
        return Err("it holds no list of snippets".to_owned());
    };
    // One text, or the lines of one.
    let said = |value: Option<&Value>, between: &str| match value {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Array(lines)) => {
            lines.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(between)
        }
        _ => String::new(),
    };
    let mut found = Vec::new();
    for (name, entry) in &entries {
        let prefixes = match entry.get("prefix") {
            Some(Value::Array(all)) => all.iter().filter_map(Value::as_str).map(str::to_owned).collect(),
            Some(Value::String(one)) => vec![one.clone()],
            _ => Vec::new(),
        };
        let body = said(entry.get("body"), "\n");
        if body.is_empty() {
            continue;
        }
        let scope = if of_one {
            language.iter().cloned().collect()
        } else {
            let named = said(entry.get("scope"), ",");
            named.split(',').map(|one| one.trim().to_lowercase()).filter(|one| !one.is_empty()).collect()
        };
        let about = said(entry.get("description"), "\n");
        found.push(Snippet { prefixes, name: name.clone(), about, body, scope });
    }
    Ok(found)
}

impl SnippetsState {
    /// Reads what is new or was changed in the folders.
    fn look(&mut self, folders: &[PathBuf], now: Instant) {
        if self.looked.is_some_and(|at| now.saturating_duration_since(at) < LOOKS_AGAIN) {
            return;
        }
        self.looked = Some(now);
        let mut there = BTreeMap::new();
        for folder in folders {
            // In the folder of a project there are the settings of VS Code too.
            let of_project = folder.ends_with(".vscode");
            for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
                let path = entry.path();
                let fits = path.extension().is_some_and(|end| end == SEVERAL || end == "json" && !of_project);
                if !fits {
                    continue;
                }
                let changed = entry.metadata().and_then(|about| about.modified()).ok();
                let known = self.files.remove(&path).filter(|(at, _)| *at == changed);
                let read = known.unwrap_or_else(|| {
                    let text = std::fs::read_to_string(&path).map_err(|err| err.to_string());
                    let found = text.and_then(|text| read_snippets(&path, &text));
                    let found = found.unwrap_or_else(|err| {
                        self.wrong = Some(format!("The snippets in {} can't be read: {err}", path.display()));
                        Vec::new()
                    });
                    (changed, found)
                });
                there.insert(path, read);
            }
        }
        self.files = there;
    }

    fn of_language<'a>(&'a self, language: &'a str) -> impl Iterator<Item = &'a Snippet> {
        let all = self.files.values().flat_map(|(_, snippets)| snippets);
        all.filter(move |one| one.scope.is_empty() || one.scope.iter().any(|name| name == language))
    }
}

/// The rows of the list, one for each word a snippet is found by. `like` is a row of the server, whose place they take.
fn rows(snippets: impl Iterator<Item = Snippet>, like: Option<&Completion>) -> Vec<Completion> {
    let row = |text: String, one: &Snippet| Completion {
        text,
        detail: one.name.clone(),
        insert_text: None,
        parameters: String::new(),
        origin: one.name.clone(),
        filter: None,
        snippet: Some(one.body.clone()),
        commit: String::new(),
        preselect: false,
        documentation: match &*one.about {
            "" => format!("```\n{}\n```", one.body),
            about => format!("{about}\n\n```\n{}\n```", one.body),
        },
        kind: "snippet",
        additional_edits: Vec::new(),
        replacement_start: like.and_then(|like| like.replacement_start),
        replacement_end: like.and_then(|like| like.replacement_end),
        resolve_item: None,
    };
    snippets.flat_map(|one| one.prefixes.iter().map(|text| row(text.clone(), &one)).collect::<Vec<_>>()).collect()
}

/// Whether a word that begins at `start` stands for itself. Behind a dot it is part of something, where no snippet fits.
fn stands_alone(line: &str, start: usize) -> bool {
    let before = line.get(..start).unwrap_or_default();
    !before.ends_with(['.', '"', '\'']) && !before.ends_with("::") && !before.ends_with("->")
}

/// What a new file for a language begins with.
fn first_text(language: &str) -> String {
    format!(
        "{{\n\t// Your snippets for {language}. Each has a name, the word it is found by and the text it writes.\n\
         \t// $1 and $2 are the places Tab goes to, ${{1:name}} has a text to begin with, $0 is the last place.\n\
         \t//\n\
         \t// \"Print to the console\": {{\n\
         \t//\t\"prefix\": \"log\",\n\
         \t//\t\"body\": [\"print($1)\", \"$0\"],\n\
         \t//\t\"description\": \"Writes something to the console\"\n\
         \t// }}\n}}\n"
    )
}

impl HexApp {
    pub(super) fn snippets_commands() -> Vec<CommandDescriptor> {
        let command = |id: &'static str, label: &'static str, category: &'static str| CommandDescriptor {
            id,
            label,
            category,
            shortcut: "",
            action: AppAction::RunCommand(id.to_owned()),
        };
        vec![
            command(CONFIGURE, "Snippets: Configure Snippets for This Language", "Preferences"),
            command(INSERT, "Snippets: Insert Snippet...", "Edit"),
            command(SURROUND, "Snippets: Surround with Snippet...", "Edit"),
        ]
    }

    pub(super) fn snippets_run_command(&mut self, cmd: &str) -> bool {
        match cmd {
            CONFIGURE => self.snippets_edit(),
            INSERT => self.snippets_list(false),
            SURROUND => self.snippets_list(true),
            _ => return false,
        }
        true
    }

    /// Lists the snippets of the language of the text in front, or those that go around what is selected. The one that is picked is
    /// written at the caret.
    fn snippets_list(&mut self, surround: bool) {
        let Some(language) = self.snippets_language() else {
            self.set_status("Open a file to insert a snippet into.", false);
            return;
        };
        self.snippets_look();
        let mut found: Vec<Snippet> = self.snippets.of_language(&language).cloned().collect();
        if surround {
            found.retain(|one| one.body.contains(SELECTED));
            let own = read_snippets(Path::new("surround.code-snippets"), OWN).unwrap_or_default();
            found.extend(own.into_iter().filter(|one| one.scope.contains(&language)));
        }
        if self.snippets_say_what_is_wrong() && found.is_empty() {
            return;
        }
        if surround && found.is_empty() {
            self.set_status("There is nothing for this language yet. A snippet with $TM_SELECTED_TEXT in it goes around what is selected.", false);
            return;
        }
        if found.is_empty() {
            self.set_status("There are no snippets for this language yet, \"Snippets: Configure Snippets for This Language\" makes some.", false);
            return;
        }
        found.sort_by_key(|one| one.name.to_lowercase());
        let row = |one: Snippet| {
            let mut choice = Choice::new("snippet", one.name);
            choice.icon = "symbol-snippet".to_owned();
            choice.quiet = one.prefixes.join(", ");
            choice.detail = one.about.lines().next().unwrap_or_default().to_owned();
            (choice, DawnPick::Snippet(one.body))
        };
        let title = if surround { "Select a snippet to put around the selection" } else { "Select a snippet to insert" };
        self.dawn_pick(title, found.into_iter().map(row).collect());
    }

    /// Writes a snippet at the caret and goes to the first place to fill in. One with the clipboard in it waits for the desktop to hand
    /// that over.
    pub(super) fn snippets_insert(&mut self, body: &str) {
        if body.contains(CLIPBOARD) {
            self.snippets.waits = Some(body.to_owned());
            self.shell_ask_clipboard(ClipboardFor::Snippets);
        } else {
            self.snippets_write(body);
        }
    }

    /// The text of the clipboard, which a snippet asked for.
    pub(super) fn snippets_take_clipboard(&mut self, text: &str) {
        self.snippets.clipboard = Some(text.replace("\r\n", "\n"));
        self.snippets_set_context();
        if let Some(body) = self.snippets.waits.take() {
            self.snippets_write(&body);
        }
    }

    /// Tells the text in front what the variables of a snippet stand for.
    fn snippets_set_context(&mut self) {
        let path = self.editor.active_path().map(Path::to_path_buf);
        let root = path.as_ref().and_then(|path| self.nav_roots().into_iter().find(|root| path.starts_with(root)));
        let written = |path: PathBuf| path.to_string_lossy().into_owned();
        let context = SnippetContext {
            file_path: path.map(written),
            workspace: root.or_else(|| self.primary_root()).map(written),
            clipboard: self.snippets.clipboard.clone(),
            now: Some(local_time),
        };
        self.with_mounted_editor(|code| code.set_snippet_context(context));
    }

    fn snippets_write(&mut self, body: &str) {
        self.snippets_set_context();
        self.with_editor(|ed| {
            if let Some(code) = ed.active_widget_mut() {
                code.insert_snippet(body);
                code.reveal_caret();
            }
        });
        self.mount_active_editor();
        self.after_direct_edit();
        self.focus_editor_slot();
    }

    /// Says what is wrong with a file of snippets, once each time it's saved.
    fn snippets_say_what_is_wrong(&mut self) -> bool {
        let wrong = self.snippets.wrong.take();
        let is_wrong = wrong.is_some();
        if let Some(wrong) = wrong {
            self.set_status(wrong, true);
        }
        is_wrong
    }

    /// Reads what is new in the user's folder and in the project's.
    fn snippets_look(&mut self) {
        let mut folders: Vec<PathBuf> = self.snippets_folder().into_iter().collect();
        folders.extend(self.primary_root().map(|root| root.join(".vscode")));
        self.snippets.look(&folders, Instant::now());
    }

    /// The folder beside the settings, `None` for a Hex that keeps nothing.
    fn snippets_folder(&self) -> Option<PathBuf> {
        Some(self.session_state.terminal_file.as_ref()?.parent()?.join("snippets"))
    }

    fn snippets_language(&mut self) -> Option<String> {
        let language = self.with_editor(|ed| ed.active_tab().map(|tab| tab.language_id()));
        self.mount_active_editor();
        language.map(|language| match &*language.to_lowercase() {
            "c#" => "csharp".to_owned(),
            "c++" => "cpp".to_owned(),
            "bash" => "shellscript".to_owned(),
            other => other.to_owned(),
        })
    }

    /// Opens the file with the user's own for the language of the text in front, a new one with an example in it.
    fn snippets_edit(&mut self) {
        let Some(language) = self.snippets_language() else {
            self.set_status("Open a file in the language the snippets are for.", false);
            return;
        };
        let (Some(folder), Some(storage)) = (self.snippets_folder(), self.session_state.storage.clone())
        else {
            self.set_status("HexRS has no folder for settings here, so it can't keep snippets.", true);
            return;
        };
        let path = folder.join(format!("{language}.json"));
        if !path.exists()
            && let Err(err) = storage.write(&path, &first_text(&language))
        {
            self.set_status(format!("Could not write {}: {err}", path.display()), true);
            return;
        }
        self.open_file_at(path, None, None);
    }

    /// Adds the snippets that go with the word at `mark` to what is offered there.
    pub(super) fn snippets_offer(&mut self, mark: &RequestMark, items: &mut Vec<Completion>) {
        let typed = mark.line_text.get(mark.word_start..mark.at.column).unwrap_or_default();
        let Some(first) = typed.chars().next() else {
            return;
        };
        if !stands_alone(&mark.line_text, mark.word_start) {
            return;
        }
        let Some(language) = self.snippets_language() else {
            return;
        };
        self.snippets_look();
        let fits = |one: &&Snippet| {
            one.prefixes.iter().any(|word| word.to_lowercase().contains(&first.to_lowercase().to_string()))
        };
        let found: Vec<Snippet> = self.snippets.of_language(&language).filter(fits).cloned().collect();
        items.extend(rows(found.into_iter(), items.first()));
        self.snippets_say_what_is_wrong();
    }

    /// What is suggested can have variables in it, those of a language server too.
    pub(super) fn snippets_prepare(&mut self, items: &[Completion]) {
        let mut snippets = items.iter().filter_map(|item| item.snippet.as_deref()).peekable();
        if snippets.peek().is_none() {
            return;
        }
        if snippets.any(|body| body.contains(CLIPBOARD)) {
            self.shell_ask_clipboard(ClipboardFor::Snippets);
        }
        self.snippets_set_context();
    }

    /// Copies the user's snippets from VS Code. Files that Hex has already stay as they are. How many came over.
    pub(super) fn snippets_import(&mut self) -> usize {
        let from = vscode_file("settings.json").or_else(|| vscode_file("keybindings.json"));
        let from = from.and_then(|file| Some(file.parent()?.join("snippets")));
        let (Some(from), Some(to), Some(storage)) =
            (from, self.snippets_folder(), self.session_state.storage.clone())
        else {
            return 0;
        };
        let mut copied = 0;
        for entry in std::fs::read_dir(from).into_iter().flatten().flatten() {
            let to = to.join(entry.file_name());
            let fits = to.extension().is_some_and(|end| end == "json" || end == SEVERAL);
            if fits
                && !to.exists()
                && let Ok(text) = std::fs::read_to_string(entry.path())
                && storage.write(&to, &text).is_ok()
            {
                copied += 1;
            }
        }
        copied
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PYTHON: &str = r#"{
        // A comment, as VS Code allows.
        "Main": { "prefix": ["main", "ifmain"], "body": ["if __name__ == \"__main__\":", "\t${1:main}()", "$0"] },
        "Log": { "prefix": "log", "body": "print($1)", "description": "Writes a line", },
        "Nothing to write": { "prefix": "x" },
    }"#;

    #[test]
    fn a_file_of_a_language_is_read() {
        let found = read_snippets(Path::new("snippets/python.json"), PYTHON).unwrap();
        assert_eq!(found.len(), 2);
        let main = found.iter().find(|one| one.name == "Main").unwrap();
        assert_eq!(main.body, "if __name__ == \"__main__\":\n\t${1:main}()\n$0");
        assert_eq!(main.scope, ["python"]);
        let rows = rows(found.into_iter(), None);
        let mut words: Vec<&str> = rows.iter().map(|row| &*row.text).collect();
        words.sort_unstable();
        assert_eq!(words, ["ifmain", "log", "main"]);
    }

    #[test]
    fn a_file_for_several_languages_says_which() {
        let text = r#"{ "A": { "scope": "rust, python", "prefix": "a", "body": "a" }, "B": { "prefix": "b", "body": "b" } }"#;
        let path = Path::new("team.code-snippets");
        let mut state = SnippetsState::default();
        state.files.insert(path.to_owned(), (None, read_snippets(path, text).unwrap()));
        let names = |language: &str| state.of_language(language).map(|one| one.name.clone()).collect::<Vec<_>>();
        assert_eq!(names("rust"), ["A", "B"]);
        assert_eq!(names("cpp"), ["B"]);
    }

    #[test]
    fn a_new_file_reads_and_holds_none_yet() {
        assert_eq!(read_snippets(Path::new("rust.json"), &first_text("rust")), Ok(Vec::new()));
        assert!(read_snippets(Path::new("rust.json"), "{ \"a\": ").is_err());
    }

    #[test]
    fn everything_that_hex_puts_around_a_text_has_a_place_for_it() {
        let own = read_snippets(Path::new("surround.code-snippets"), OWN).expect("they can be read");
        assert!(own.len() > 20);
        for one in own {
            assert!(one.body.contains(SELECTED) && !one.scope.is_empty() && one.prefixes.is_empty(), "{}", one.name);
        }
    }

    #[test]
    fn no_snippet_behind_a_dot() {
        assert!(stands_alone("    ma", 4));
        assert!(!stands_alone("self.ma", 5));
        assert!(!stands_alone("std::ma", 5));
    }
}
