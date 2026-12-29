//! The models a program offers and how much each may think, as the program said it itself. Hex knows none by name, because they
//! change every few weeks. What was said last is kept, so that the lists are there before a program is started again.

use std::collections::HashMap;
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::driver::effort_word;
use super::model::ProviderKind;
use crate::editor::write_note;

/// How a program calls its own choice. Hex sends nothing for it.
pub const BY_ITSELF: &str = "Default model";
/// A program with more models than this has them from somewhere else.
const MOST: usize = 500;
/// A program with more commands than this has them from somewhere else.
const MOST_COMMANDS: usize = 1000;
/// The file is written by Hex and stays small. A larger one isn't read.
const LARGEST: u64 = 256 * 1024;

/// What Hex knows of the model that a program takes if nobody chooses one.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Mark {
    #[default]
    No,
    /// The program said that it takes this one.
    Own,
    /// Its maker recommends it. A person may have set another one in the program, which hasn't said so.
    Recommended,
}

/// One model as the program offers it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Model {
    /// What the program wants to hear.
    pub value: String,
    pub name: String,
    /// What the program says about it.
    #[serde(default)]
    pub says: String,
    /// How the program calls it in an answer, where that is another word than `value`.
    #[serde(default)]
    pub answers_as: String,
    /// How much it may think, from the least to the most, in the words of the program. Empty where it can't be chosen.
    #[serde(default)]
    pub efforts: Vec<String>,
    /// What it takes of these if nobody chooses, where the program says so.
    #[serde(default)]
    pub own_effort: String,
    /// The program keeps it apart from the newer ones.
    #[serde(default)]
    pub is_older: bool,
    #[serde(default)]
    pub mark: Mark,
}

impl Model {
    /// Whether the program means it with this word.
    pub fn is(&self, word: &str) -> bool {
        !word.is_empty() && (self.value == word || self.answers_as == word)
    }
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
        let read = || serde_json::from_slice::<HashMap<ProviderKind, Vec<Model>>>(&std::fs::read(file).ok()?).ok();
        let mut known = if fits { read().unwrap_or_default() } else { HashMap::new() };
        for models in known.values_mut() {
            models.retain(|model| !model.value.is_empty());
        }
        known.retain(|_, models| !models.is_empty());
        Self(known)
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
            let _ = write_note(file, &text);
        }
        true
    }

    /// Whether the program has said its models once.
    pub fn has(&self, kind: ProviderKind) -> bool {
        self.0.contains_key(&kind)
    }

    /// What can be chosen, in the order of the program.
    pub fn of(&self, kind: ProviderKind) -> &[Model] {
        self.0.get(&kind).map_or(&[], Vec::as_slice)
    }

    /// The one that the program calls so.
    pub fn named(&self, kind: ProviderKind, word: &str) -> Option<&Model> {
        self.of(kind).iter().find(|model| model.is(word))
    }

    /// The one that it takes by itself, as far as it said so or its maker recommends one.
    pub fn marked(&self, kind: ProviderKind) -> Option<&Model> {
        self.of(kind).iter().find(|model| model.mark != Mark::No)
    }

    /// How a button calls the model of a chat. One that isn't in the list has its raw name. Without a chosen one it is the one that
    /// the program `uses`, as it said in an answer, or its own choice if it said that. A recommendation is no such thing.
    pub fn called(&self, kind: ProviderKind, chosen: &str, uses: &str) -> String {
        let word = if chosen.is_empty() { uses } else { chosen };
        if !word.is_empty() {
            return self.named(kind, word).map_or(word, |model| &model.name).to_owned();
        }
        self.marked(kind).filter(|model| model.mark == Mark::Own).map_or(BY_ITSELF, |model| &model.name).to_owned()
    }

    /// How much `model` may think. One that isn't in the list, such as one of last month, is taken for the program's own.
    pub fn efforts(&self, kind: ProviderKind, model: &str) -> Vec<String> {
        match self.named(kind, model).or_else(|| self.marked(kind)).or(self.of(kind).first()) {
            Some(model) => model.efforts.clone(),
            None if kind == ProviderKind::Local => Vec::new(),
            None => words(["low", "medium", "high"]),
        }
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

fn is(value: &Value, what: &str) -> bool {
    value.get(what).and_then(Value::as_bool) == Some(true)
}

fn that_can_be_chosen(models: impl Iterator<Item = Model>) -> Vec<Model> {
    models.filter(|model| !model.value.is_empty() && !model.name.is_empty()).take(MOST).collect()
}

/// From the answer of Claude Code to its first request. The entry `default` stands for one of the others, which it names.
pub fn of_claude(answer: &Value) -> Vec<Model> {
    let own = list(answer, "models").find(|model| text(model, "value") == "default").map(|own| text(own, "resolvedModel")).unwrap_or_default();
    let others = list(answer, "models").filter(|model| text(model, "value") != "default").map(|model| Model {
        value: text(model, "value"),
        name: text(model, "displayName"),
        says: text(model, "description"),
        answers_as: text(model, "resolvedModel"),
        efforts: words(list(model, "supportedEffortLevels").filter_map(Value::as_str)),
        own_effort: String::new(),
        is_older: is(model, "overflow"),
        mark: Mark::No,
    });
    let mut models = that_can_be_chosen(others);
    if let Some(model) = models.iter_mut().find(|model| model.is(&own)) {
        (model.mark, model.is_older) = (Mark::Own, false);
    }
    models
}

/// From the answer of Codex to `model/list` and to `config/read`. The second has a model only if the person has set one. If not, only
/// the recommendation of the maker is known.
pub fn of_codex(answer: &Value, settings: &Value) -> Vec<Model> {
    let config = settings.get("config").unwrap_or(&Value::Null);
    let (own, own_effort) = (text(config, "model"), text(config, "model_reasoning_effort"));
    let shown = list(answer, "data").filter(|model| !is(model, "hidden") || text(model, "model") == own);
    let mut models = that_can_be_chosen(shown.map(|model| Model {
        value: text(model, "model"),
        name: text(model, "displayName"),
        says: text(model, "description"),
        efforts: words(list(model, "supportedReasoningEfforts").filter_map(|one| one.get("reasoningEffort")?.as_str())),
        own_effort: effort_word(if own_effort.is_empty() { model.get("defaultReasoningEffort").and_then(Value::as_str).unwrap_or_default() } else { &own_effort }).unwrap_or_default(),
        mark: if own.is_empty() && is(model, "isDefault") { Mark::Recommended } else { Mark::No },
        ..Model::default()
    }));
    if models.is_empty() || own.is_empty() {
        return models;
    }
    match models.iter_mut().find(|model| model.is(&own)) {
        Some(model) => model.mark = Mark::Own,
        // One that Codex doesn't offer, set by hand.
        None => models.insert(0, Model { value: own.clone(), name: own, own_effort: effort_word(&own_effort).unwrap_or_default(), mark: Mark::Own, ..Model::default() }),
    }
    models
}

/// From the options of a session of Antigravity. All of its models have the same steps. `is_new` says that nobody has chosen
/// anything in this session yet.
pub fn of_agy(session: &Value, is_new: bool) -> Vec<Model> {
    let option = |id: &str| list(session, "configOptions").find(|option| text(option, "id") == id);
    let Some(models) = option("model") else { return Vec::new() };
    let efforts = option("thought_level").map(|option| words(list(option, "options").filter_map(|one| one.get("value")?.as_str()))).unwrap_or_default();
    let now = |option: Option<&Value>| option.filter(|_| is_new).map(|option| text(option, "currentValue")).unwrap_or_default();
    let (own, own_effort) = (now(Some(models)), effort_word(&now(option("thought_level"))).unwrap_or_default());
    that_can_be_chosen(list(models, "options").map(|one| Model {
        value: text(one, "value"),
        name: text(one, "name"),
        says: text(one, "description"),
        efforts: efforts.clone(),
        own_effort: own_effort.clone(),
        mark: if !own.is_empty() && text(one, "value") == own { Mark::Own } else { Mark::No },
        ..Model::default()
    }))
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

    fn names(models: &[Model]) -> Vec<(&str, &str, usize, Mark)> {
        models.iter().map(|model| (model.value.as_str(), model.name.as_str(), model.efforts.len(), model.mark)).collect()
    }

    fn codex_list() -> Value {
        json!({ "data": [
            { "model": "gpt-a", "displayName": "GPT A", "description": "The large one.", "isDefault": true, "defaultReasoningEffort": "medium",
              "supportedReasoningEfforts": [{ "reasoningEffort": "low" }, { "reasoningEffort": "ultra" }] },
            { "model": "gpt-b", "displayName": "GPT B", "hidden": true },
            { "model": "gpt-c", "displayName": "GPT C" },
        ] })
    }

    #[test]
    fn each_program_says_its_models_in_its_own_way() {
        let claude = of_claude(&json!({ "models": [
            { "value": "default", "resolvedModel": "claude-opus-5-6", "displayName": "Default (recommended)", "supportedEffortLevels": ["low", "xhigh", "max"] },
            { "value": "opus", "resolvedModel": "claude-opus-5-6", "displayName": "Opus 5.6", "description": "For complex work", "supportedEffortLevels": ["low", "xhigh", "max"] },
            { "value": "haiku", "resolvedModel": "claude-haiku-5-5", "displayName": "Haiku 5.5" },
            { "value": "claude-opus-5", "resolvedModel": "claude-opus-5", "displayName": "Opus 5", "overflow": true },
        ] }));
        assert_eq!(names(&claude), [("opus", "Opus 5.6", 3, Mark::Own), ("haiku", "Haiku 5.5", 0, Mark::No), ("claude-opus-5", "Opus 5", 0, Mark::No)]);
        assert_eq!((claude[0].says.as_str(), claude[0].is_older, claude[2].is_older), ("For complex work", false, true));
        assert!(claude[0].is("claude-opus-5-6") && claude[0].is("opus") && !claude[1].is(""));
        let session = json!({ "configOptions": [
            { "id": "model", "currentValue": "neon", "options": [{ "value": "carbon", "name": "Carbon" }, { "value": "neon", "name": "Neon" }] },
            { "id": "thought_level", "currentValue": "high", "options": [{ "value": "low", "name": "Low" }, { "value": "high", "name": "High" }] },
        ] });
        let agy = of_agy(&session, true);
        assert_eq!(names(&agy), [("carbon", "Carbon", 2, Mark::No), ("neon", "Neon", 2, Mark::Own)]);
        assert_eq!(agy[1].own_effort, "high");
        assert!(of_agy(&session, false).iter().all(|model| model.mark == Mark::No && model.own_effort.is_empty()), "somebody may have chosen that one");
        // An older or a newer program that says it differently changes nothing.
        let strange = json!({ "models": "many", "data": [], "configOptions": [{ "id": "model" }] });
        assert_eq!((of_claude(&strange), of_codex(&strange, &strange), of_agy(&strange, true)), (vec![], vec![], vec![]));
    }

    #[test]
    fn a_default_is_only_called_so_if_the_program_said_it() {
        let recommended = of_codex(&codex_list(), &Value::Null);
        assert_eq!(names(&recommended), [("gpt-a", "GPT A", 2, Mark::Recommended), ("gpt-c", "GPT C", 0, Mark::No)]);
        assert_eq!(recommended[0].own_effort, "medium");
        let set = |model: &str| json!({ "config": { "model": model, "model_reasoning_effort": "high" } });
        let own = of_codex(&codex_list(), &set("gpt-c"));
        assert_eq!(names(&own), [("gpt-a", "GPT A", 2, Mark::No), ("gpt-c", "GPT C", 0, Mark::Own)]);
        assert_eq!(own[1].own_effort, "high");
        assert_eq!(of_codex(&codex_list(), &set("gpt-b"))[1].mark, Mark::Own, "a hidden one is shown if it is the one");
        assert_eq!(names(&of_codex(&codex_list(), &set("mine")))[0], ("mine", "mine", 0, Mark::Own));

        let mut known = Known::default();
        assert_eq!(known.called(ProviderKind::Codex, "", ""), BY_ITSELF);
        known.learn(ProviderKind::Codex, recommended, None);
        assert_eq!(known.called(ProviderKind::Codex, "", ""), BY_ITSELF, "a recommendation is no default");
        assert_eq!(known.called(ProviderKind::Codex, "", "gpt-c"), "GPT C", "an answer said so");
        assert_eq!(known.called(ProviderKind::Codex, "gpt-9-new", "gpt-c"), "gpt-9-new", "the raw name of an unknown one");
        known.learn(ProviderKind::Codex, own, None);
        assert_eq!(known.called(ProviderKind::Codex, "", ""), "GPT C");
    }

    #[test]
    fn what_was_said_last_is_there_in_the_next_run() {
        let folder = tempfile::tempdir().expect("a folder");
        let file = folder.path().join("agents/models.json");
        let mut known = Known::read(&file);
        assert!(known.of(ProviderKind::Codex).is_empty());
        assert_eq!(known.efforts(ProviderKind::Codex, ""), words(["low", "medium", "high"]));
        let models = of_codex(&codex_list(), &Value::Null);
        assert!(known.learn(ProviderKind::Codex, models.clone(), Some(&file)));
        assert!(!known.learn(ProviderKind::Codex, models.clone(), Some(&file)), "nothing new");
        assert!(!known.learn(ProviderKind::Codex, Vec::new(), Some(&file)), "nothing was said");
        let known = Known::read(&file);
        assert_eq!(known.of(ProviderKind::Codex), models);
        assert_eq!((known.efforts(ProviderKind::Codex, "gpt-c"), known.efforts(ProviderKind::Codex, "gone")), (vec![], words(["low", "ultra"])));
        std::fs::write(&file, "{").expect("written");
        assert!(!Known::read(&file).has(ProviderKind::Codex));
    }

    #[test]
    fn an_effort_has_a_name_and_is_only_one_word() {
        assert_eq!(["", "low", "xhigh"].map(effort_name), ["Auto", "Low", "Extra High"]);
        assert_eq!(words(["Max ", "", "--model x", "a\u{e4}"]), ["max"]);
    }
}
