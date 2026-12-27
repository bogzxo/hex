//! The models a program offers and how much each may think, as the program said it itself. Hex knows none by name, because they
//! change every few weeks. What was said last is kept, so that the lists are there before a program is started again.

use std::collections::HashMap;
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::driver::effort_word;
use super::model::ProviderKind;
use crate::editor::write_atomic;

/// How a program calls its own choice. Hex sends nothing for it.
pub const BY_ITSELF: &str = "Default model";
/// What fits in the menu of a chat.
const MOST: usize = 14;
/// A program with more commands than this has them from somewhere else.
const MOST_COMMANDS: usize = 1000;
/// The file is written by Hex and stays small. A larger one isn't read.
const LARGEST: u64 = 256 * 1024;

/// One model, or with an empty `value` what the program takes by itself.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Model {
    /// What the program wants to hear.
    pub value: String,
    pub name: String,
    /// How much it may think, from the least to the most, in the words of the program. Empty where it can't be chosen.
    #[serde(default)]
    pub efforts: Vec<String>,
}

/// A command that a program knows itself, such as `compact`. A message that begins with `/compact` runs it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Command {
    pub name: String,
    /// What it does, in one sentence.
    pub does: String,
}

/// From the list that Claude Code and Antigravity give, which is the same.
pub fn commands(list: Option<&Value>) -> Vec<Command> {
    let one = |command: &Value| {
        let does = text(command, "description");
        let does = does.split_inclusive(". ").next().unwrap_or_default().trim_end().to_owned();
        Command { name: text(command, "name").trim_start_matches('/').to_owned(), does }
    };
    let all = list.and_then(Value::as_array).into_iter().flatten().take(MOST_COMMANDS);
    all.map(one).filter(|command| !command.name.is_empty() && !command.name.contains(char::is_whitespace)).collect()
}

/// What the programs offered when they were asked last.
#[derive(Debug, Default)]
pub struct Known(HashMap<ProviderKind, Vec<Model>>);

impl Known {
    pub fn read(file: &Path) -> Self {
        let fits = std::fs::metadata(file).is_ok_and(|about| about.len() <= LARGEST);
        let read = || serde_json::from_slice(&std::fs::read(file).ok()?).ok();
        Self(if fits { read().unwrap_or_default() } else { HashMap::new() })
    }

    /// Whether it is something new, which is then written to `file`.
    pub fn learn(&mut self, kind: ProviderKind, models: Vec<Model>, file: Option<&Path>) -> bool {
        if models.is_empty() || self.0.get(&kind) == Some(&models) {
            return false;
        }
        self.0.insert(kind, models);
        if let Some(file) = file
            && let Ok(text) = serde_json::to_vec_pretty(&self.0)
        {
            // Without the file the lists are only missing until the program is started again.
            let _ = file.parent().map(std::fs::create_dir_all);
            let _ = write_atomic(file, &text);
        }
        true
    }

    /// What can be chosen, the program's own choice first.
    pub fn of(&self, kind: ProviderKind) -> Vec<Model> {
        match self.0.get(&kind) {
            Some(models) => models.clone(),
            None => vec![Model { name: BY_ITSELF.to_owned(), efforts: words(["low", "medium", "high"]), ..Model::default() }],
        }
    }

    /// How much `model` may think. One that isn't in the list, such as one of last month, is taken for the program's own.
    pub fn efforts(&self, kind: ProviderKind, model: &str) -> Vec<String> {
        let models = self.of(kind);
        models.iter().find(|one| one.value == model).or(models.first()).map(|one| one.efforts.clone()).unwrap_or_default()
    }
}

/// How the pill calls an effort. The empty word leaves it to the program.
pub fn effort_name(word: &str) -> String {
    if word == "xhigh" {
        return "Extra High".to_owned();
    }
    let mut letters = word.chars();
    letters.next().map_or_else(|| "Auto".to_owned(), |first| first.to_ascii_uppercase().to_string() + letters.as_str())
}

fn words<'a>(from: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    from.into_iter().filter_map(effort_word).collect()
}

fn text(value: &Value, key: &str) -> String {
    value.get(key).and_then(Value::as_str).unwrap_or_default().to_owned()
}

fn list<'a>(value: &'a Value, key: &str) -> impl Iterator<Item = &'a Value> {
    value.get(key).and_then(Value::as_array).into_iter().flatten()
}

/// Puts the program's own choice in front, with the name of the model behind it where it is known.
fn with_its_own(name: Option<&str>, efforts: Vec<String>, models: impl Iterator<Item = Model>) -> Vec<Model> {
    let name = name.map_or_else(|| BY_ITSELF.to_owned(), |name| format!("{BY_ITSELF}, {name}"));
    let own = Model { value: String::new(), name, efforts };
    let models = models.filter(|model| !model.value.is_empty() && !model.name.is_empty());
    std::iter::once(own).chain(models).take(MOST).collect()
}

/// From the answer of Claude Code to its first request.
pub fn of_claude(answer: &Value) -> Vec<Model> {
    let efforts = |model: &Value| words(list(model, "supportedEffortLevels").filter_map(Value::as_str));
    let Some(own) = list(answer, "models").find(|model| text(model, "value") == "default") else { return Vec::new() };
    // It keeps the older ones apart itself.
    let is_older = |model: &Value| model.get("overflow").and_then(Value::as_bool) == Some(true);
    let others = || list(answer, "models").filter(|model| text(model, "value") != "default" && !is_older(model));
    let behind = others().find(|model| text(model, "resolvedModel") == text(own, "resolvedModel")).map(|model| text(model, "displayName"));
    let others = others().map(|model| Model { value: text(model, "value"), name: text(model, "displayName"), efforts: efforts(model) });
    with_its_own(behind.as_deref(), efforts(own), others)
}

/// From the answer of Codex to `model/list`. Which one it takes by itself stands in the person's settings, so only the
/// maker's choice is known, and that isn't said.
pub fn of_codex(answer: &Value) -> Vec<Model> {
    let efforts = |model: &Value| words(list(model, "supportedReasoningEfforts").filter_map(|one| one.get("reasoningEffort")?.as_str()));
    let is = |model: &Value, what: &str| model.get(what).and_then(Value::as_bool) == Some(true);
    let mut shown = list(answer, "data").filter(|model| !is(model, "hidden")).peekable();
    if shown.peek().is_none() {
        return Vec::new();
    }
    let own = list(answer, "data").find(|model| is(model, "isDefault")).map(efforts).unwrap_or_default();
    with_its_own(None, own, shown.map(|model| Model { value: text(model, "model"), name: text(model, "displayName"), efforts: efforts(model) }))
}

/// From the options of a session of Antigravity. All of its models have the same steps. `is_new` says that nobody has chosen
/// anything in this session yet.
pub fn of_agy(session: &Value, is_new: bool) -> Vec<Model> {
    let option = |id: &str| list(session, "configOptions").find(|option| text(option, "id") == id);
    let Some(models) = option("model") else { return Vec::new() };
    let efforts = option("thought_level").map(|option| words(list(option, "options").filter_map(|one| one.get("value")?.as_str()))).unwrap_or_default();
    let now = text(models, "currentValue");
    let own = list(models, "options").find(|one| is_new && text(one, "value") == now).map(|one| text(one, "name"));
    let others = list(models, "options").map(|one| Model { value: text(one, "value"), name: text(one, "name"), efforts: efforts.clone() });
    let models = with_its_own(own.as_deref(), efforts.clone(), others);
    if models.len() > 1 { models } else { Vec::new() }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_command_says_in_one_sentence_what_it_does() {
        let list = json!([{ "name": "compact", "description": "Makes room. Sums up what was said." }, { "name": "/goal" }, { "name": "two words" }, {}]);
        let found: Vec<(String, String)> = commands(Some(&list)).into_iter().map(|one| (one.name, one.does)).collect();
        assert_eq!(found, [("compact".to_owned(), "Makes room.".to_owned()), ("goal".to_owned(), String::new())]);
        assert!(commands(None).is_empty());
    }

    fn names(models: &[Model]) -> Vec<(&str, &str, usize)> {
        models.iter().map(|model| (model.value.as_str(), model.name.as_str(), model.efforts.len())).collect()
    }

    #[test]
    fn each_program_says_its_models_in_its_own_way() {
        let claude = of_claude(&json!({ "models": [
            { "value": "default", "resolvedModel": "claude-opus-5-6", "displayName": "Default (recommended)", "supportedEffortLevels": ["low", "xhigh", "max"] },
            { "value": "opus", "resolvedModel": "claude-opus-5-6", "displayName": "Opus 5.6", "supportedEffortLevels": ["low", "xhigh", "max"] },
            { "value": "haiku", "resolvedModel": "claude-haiku-5-5", "displayName": "Haiku 5.5" },
            { "value": "claude-opus-5", "resolvedModel": "claude-opus-5", "displayName": "Opus 5", "overflow": true },
        ] }));
        assert_eq!(names(&claude), [("", "Default model, Opus 5.6", 3), ("opus", "Opus 5.6", 3), ("haiku", "Haiku 5.5", 0)]);
        let codex = of_codex(&json!({ "data": [
            { "model": "gpt-a", "displayName": "GPT A", "isDefault": true, "supportedReasoningEfforts": [{ "reasoningEffort": "low" }, { "reasoningEffort": "ultra" }] },
            { "model": "gpt-b", "displayName": "GPT B", "hidden": true },
        ] }));
        assert_eq!(names(&codex), [("", "Default model", 2), ("gpt-a", "GPT A", 2)]);
        let session = json!({ "configOptions": [
            { "id": "model", "currentValue": "neon", "options": [{ "value": "carbon", "name": "Carbon" }, { "value": "neon", "name": "Neon" }] },
            { "id": "thought_level", "currentValue": "high", "options": [{ "value": "low", "name": "Low" }, { "value": "high", "name": "High" }] },
        ] });
        assert_eq!(names(&of_agy(&session, true)), [("", "Default model, Neon", 2), ("carbon", "Carbon", 2), ("neon", "Neon", 2)]);
        assert_eq!(of_agy(&session, false)[0].name, BY_ITSELF, "somebody may have chosen that one");
        // An older or a newer program that says it differently changes nothing.
        let strange = json!({ "models": "many", "data": [], "configOptions": [{ "id": "model" }] });
        assert_eq!((of_claude(&strange), of_codex(&strange), of_agy(&strange, true)), (vec![], vec![], vec![]));
    }

    #[test]
    fn what_was_said_last_is_there_in_the_next_run() {
        let folder = tempfile::tempdir().expect("a folder");
        let file = folder.path().join("agents/models.json");
        let mut known = Known::read(&file);
        assert_eq!(names(&known.of(ProviderKind::Codex)), [("", BY_ITSELF, 3)]);
        let models = vec![Model { name: BY_ITSELF.into(), ..Model::default() }, Model { value: "a".into(), name: "A".into(), efforts: words(["max"]) }];
        assert!(known.learn(ProviderKind::Codex, models.clone(), Some(&file)));
        assert!(!known.learn(ProviderKind::Codex, models.clone(), Some(&file)), "nothing new");
        assert!(!known.learn(ProviderKind::Codex, Vec::new(), Some(&file)), "nothing was said");
        let known = Known::read(&file);
        assert_eq!(known.of(ProviderKind::Codex), models);
        assert_eq!((known.efforts(ProviderKind::Codex, "a"), known.efforts(ProviderKind::Codex, "gone")), (words(["max"]), vec![]));
        std::fs::write(&file, "{").expect("written");
        assert_eq!(Known::read(&file).of(ProviderKind::Codex).len(), 1);
    }

    #[test]
    fn an_effort_has_a_name_and_is_only_one_word() {
        assert_eq!(["", "low", "xhigh"].map(effort_name), ["Auto", "Low", "Extra High"]);
        assert_eq!(words(["Max ", "", "--model x", "a\u{e4}"]), ["max"]);
    }
}
