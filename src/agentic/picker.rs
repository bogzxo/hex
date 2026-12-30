//! The list to choose a model from: the models of every program that is there, those used last on top, and beside the rows what the
//! program says of the chosen one and how much it may think. The rows are made here, the list itself is a [`CommandPalette`].
//!
//! [`CommandPalette`]: horizon_ui::palette::CommandPalette

use std::collections::{HashMap, HashSet};

use horizon_ui::look::{Icon, Ink};
use horizon_ui::lists::LineSign;
use horizon_ui::palette::{PaletteRow, PaletteSide};
use horizon_ui::theme::Tone;
use serde::{Deserialize, Serialize};

use super::model::ProviderKind;
use super::models::{BY_ITSELF, Mark, Model, effort_name};

/// The buttons beside the rows.
pub const FOR_PROGRAM: &str = "default.program";
pub const FOR_PROJECT: &str = "default.project";
/// How many of the models used last are shown, and how many are kept.
const SHOWN: usize = 3;
const KEPT: usize = 12;

/// A model of a program with the effort that goes with it, empty where the program decides.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Choice {
    pub kind: ProviderKind,
    pub model: String,
    #[serde(default)]
    pub effort: String,
}

/// One program and what is known of its models.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Offer {
    /// Its version, or why it can't be used.
    pub says: String,
    pub is_ready: bool,
    pub models: Vec<Model>,
    /// Why its models aren't known, or that they are on the way.
    pub trouble: Option<Trouble>,
    /// What the person had Hex begin its chats with.
    pub default: Option<Choice>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Trouble {
    Loading,
    Failed(String),
}

/// What a row does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    Takes(Choice),
    /// Shows the older models of a program, or folds them again.
    Older(ProviderKind),
    /// Asks the program for its models once more.
    Asks(ProviderKind),
    /// Opens the page of the model on this machine.
    SetsUp,
}

/// What the list is made from.
#[derive(Debug, Clone, Default)]
pub struct Offers {
    /// In the order they are shown.
    pub programs: Vec<(ProviderKind, Offer)>,
    /// The newest first.
    pub used: Vec<Choice>,
    /// What the chat has now.
    pub now: Option<Choice>,
    pub open: HashSet<ProviderKind>,
    /// The default of the project, if there is a project.
    pub project: Option<Choice>,
    pub has_project: bool,
}

/// The rows as they stand, and what each does by its id.
#[derive(Debug, Default)]
pub struct Rows {
    pub rows: Vec<PaletteRow>,
    pub targets: HashMap<String, Target>,
}

impl Rows {
    fn add(&mut self, row: PaletteRow, target: Target) {
        self.targets.insert(row.id.clone(), target);
        self.rows.push(row);
    }
}

/// Puts a choice on top of those used last.
pub fn remember(used: &mut Vec<Choice>, choice: Choice) {
    used.retain(|one| (one.kind, &one.model) != (choice.kind, &choice.model));
    used.insert(0, choice);
    used.truncate(KEPT);
}

fn effort_shown(effort: &str) -> String {
    if effort.is_empty() { String::new() } else { effort_name(effort) }
}

const fn tag_of(mark: Mark) -> &'static str {
    match mark {
        Mark::No => "",
        Mark::Own => "Default",
        Mark::Recommended => "Recommended",
    }
}

impl Offer {
    /// The default that the person set stands before that of the program. What a maker recommends is no default.
    fn tag(&self, model: &Model) -> &'static str {
        match &self.default {
            Some(default) if model.is(&default.model) => tag_of(Mark::Own),
            Some(_) if model.mark == Mark::Own => "",
            _ => tag_of(model.mark),
        }
    }
}

/// Whether every word that is typed is in the name, the word the program wants, or the title of the program.
fn fits(kind: ProviderKind, model: &Model, typed: &str) -> bool {
    let all = format!("{} {} {}", kind.title(), model.name, model.value).to_lowercase();
    typed.to_lowercase().split_whitespace().all(|word| all.contains(word))
}

impl Offers {
    fn offer(&self, kind: ProviderKind) -> Option<&Offer> {
        self.programs.iter().find(|(one, _)| *one == kind).map(|(_, offer)| offer)
    }

    pub fn model(&self, kind: ProviderKind, word: &str) -> Option<&Model> {
        let is_it = |model: &&Model| if word.is_empty() { model.mark == Mark::Own } else { model.is(word) };
        self.offer(kind)?.models.iter().find(is_it)
    }

    /// The effort that a model has when somebody goes to it: that of the chat, or the one it was used with last.
    pub fn effort_of(&self, kind: ProviderKind, word: &str) -> String {
        let is_it = |choice: &&Choice| choice.kind == kind && choice.model == word;
        let last = self.now.iter().chain(&self.used).find(is_it).map(|choice| choice.effort.clone()).unwrap_or_default();
        let knows = |model: &Model| model.efforts.contains(&last);
        // A model that was typed by hand has whatever it was given.
        if self.model(kind, word).is_none_or(knows) { last } else { String::new() }
    }

    /// Whether the chat has the model of this choice.
    pub fn is_now(&self, choice: &Choice) -> bool {
        let of_chat = |now: &Choice| (now.kind, &now.model) == (choice.kind, &choice.model);
        self.model(choice.kind, &choice.model).map_or_else(|| self.now.as_ref().is_some_and(of_chat), |model| self.has_now(choice.kind, model))
    }

    fn has_now(&self, kind: ProviderKind, model: &Model) -> bool {
        let Some(now) = self.now.as_ref().filter(|now| now.kind == kind) else { return false };
        // Without a choice it is the one that the program takes by itself.
        if now.model.is_empty() { model.mark == Mark::Own } else { model.is(&now.model) }
    }

    fn row(&self, place: &str, kind: ProviderKind, model: &Model, typed: &str) -> PaletteRow {
        let id = format!("{place}/{}/{}", kind.code(), model.value);
        let row = PaletteRow::new(id, &*model.name);
        if self.has_now(kind, model) { row.with_sign(LineSign::Icon(Icon::CHECK, Ink::Tone(Tone::Accent))) } else { row }.marked(typed)
    }

    /// The rows for what is typed.
    pub fn rows(&self, typed: &str) -> Rows {
        let typed = typed.trim();
        let mut rows = Rows::default();
        if typed.is_empty() {
            self.add_used(&mut rows);
        }
        for (kind, offer) in &self.programs {
            self.add_program(&mut rows, *kind, offer, typed);
        }
        self.add_typed(&mut rows, typed);
        rows
    }

    fn add_used(&self, rows: &mut Rows) {
        let is_there = |choice: &&Choice| self.offer(choice.kind).is_some_and(|offer| offer.is_ready);
        for choice in self.used.iter().filter(is_there).take(SHOWN) {
            if rows.rows.is_empty() {
                rows.rows.push(PaletteRow::head("Last Used"));
            }
            let unknown = Model { value: choice.model.clone(), name: choice.model.clone(), ..Model::default() };
            let model = self.model(choice.kind, &choice.model).unwrap_or(&unknown);
            let row = self.row("used", choice.kind, model, "").with_note(effort_shown(&choice.effort)).saying_at_end(choice.kind.title());
            rows.add(row, Target::Takes(choice.clone()));
        }
    }

    fn add_program(&self, rows: &mut Rows, kind: ProviderKind, offer: &Offer, typed: &str) {
        let shown: Vec<&Model> = offer.models.iter().filter(|model| fits(kind, model, typed)).collect();
        if !typed.is_empty() && shown.is_empty() {
            return;
        }
        rows.rows.push(PaletteRow::head(kind.title()).saying(&*offer.says));
        if offer.is_ready {
            self.add_models(rows, kind, offer, typed, &shown);
        }
        if kind == ProviderKind::Local && typed.is_empty() {
            rows.add(PaletteRow::new("local/setup", "Set Up Local AI\u{2026}").spare(), Target::SetsUp);
        }
    }

    fn add_models(&self, rows: &mut Rows, kind: ProviderKind, offer: &Offer, typed: &str, shown: &[&Model]) {
        let is_open = !typed.is_empty() || self.open.contains(&kind);
        let takes = |model: &Model| Target::Takes(Choice { kind, model: model.value.clone(), effort: self.effort_of(kind, &model.value) });
        for model in shown.iter().filter(|model| is_open || !model.is_older || self.has_now(kind, model)) {
            rows.add(self.row("all", kind, model, typed).with_tag(offer.tag(model)).saying_at_end(&*model.says), takes(model));
        }
        match &offer.trouble {
            Some(Trouble::Loading) => rows.rows.push(PaletteRow::new("", "Loading models").off(true)),
            Some(Trouble::Failed(why)) => {
                rows.add(PaletteRow::new(format!("ask/{}", kind.code()), "Try Again").saying_at_end(&**why).spare(), Target::Asks(kind));
            }
            None => {}
        }
        let older = offer.models.iter().filter(|model| model.is_older).count();
        if older > 0 && typed.is_empty() {
            let name = if is_open { "Hide Older" } else { "Show Older" };
            let many = if older == 1 { "1 model".to_owned() } else { format!("{older} models") };
            rows.add(PaletteRow::new(format!("older/{}", kind.code()), name).saying_at_end(many).spare(), Target::Older(kind));
        }
    }

    /// Any other name, for a model that isn't in the list.
    fn add_typed(&self, rows: &mut Rows, typed: &str) {
        let is_name = !typed.is_empty() && typed.len() <= 200 && !typed.contains(char::is_whitespace);
        let ready = self.programs.iter().filter(|(kind, offer)| offer.is_ready && *kind != ProviderKind::Local);
        let unknown: Vec<_> = ready.filter(|(kind, _)| is_name && self.model(*kind, typed).is_none()).collect();
        if unknown.is_empty() {
            return;
        }
        rows.rows.push(PaletteRow::head("Other Model"));
        for (kind, _) in unknown {
            let choice = Choice { kind: *kind, model: typed.to_owned(), effort: self.effort_of(*kind, typed) };
            let row = PaletteRow::new(format!("typed/{}", kind.code()), typed).saying_at_end(format!("{}, not in its list", kind.title())).spare();
            rows.add(row, Target::Takes(choice));
        }
    }

    /// What stands beside the rows for a choice.
    pub fn side(&self, choice: &Choice) -> PaletteSide {
        let title = choice.kind.title();
        let model = self.model(choice.kind, &choice.model);
        let own = model.map(|model| effort_shown(&model.own_effort)).unwrap_or_default();
        let known = model.map(|model| model.efforts.clone()).unwrap_or_default();
        let mut steps = vec![("Auto".to_owned(), own)];
        steps.extend(known.iter().map(|word| (effort_name(word), String::new())));
        let step = known.iter().position(|word| *word == choice.effort).map_or(0, |at| at + 1);
        let is_default = |default: Option<&Choice>| default.is_some_and(|default| default == choice);
        let mut buttons = vec![(FOR_PROGRAM.to_owned(), format!("For {title}"))];
        if is_default(self.offer(choice.kind).and_then(|offer| offer.default.as_ref())) {
            "Reset Program Default".clone_into(&mut buttons[0].1);
        }
        if self.has_project {
            let name = if is_default(self.project.as_ref()) { "Reset Project Default" } else { "For This Project" };
            buttons.push((FOR_PROJECT.to_owned(), name.to_owned()));
        }
        let unknown = if choice.model.is_empty() { BY_ITSELF } else { &choice.model };
        PaletteSide {
            title: model.map_or(unknown, |model| &model.name).to_owned(),
            under: title.to_owned(),
            facts: Vec::new(),
            says: model.map(|model| model.says.clone()).unwrap_or_default(),
            steps_title: "Effort".to_owned(),
            // One step is no choice.
            steps: if known.is_empty() { Vec::new() } else { steps },
            step,
            buttons_title: "Use as Default".to_owned(),
            buttons,
            secret: None,
        }
    }

    /// The word for a step of the [`side`](Self::side).
    pub fn effort_at(&self, choice: &Choice, step: usize) -> String {
        let efforts = self.model(choice.kind, &choice.model).map(|model| model.efforts.as_slice()).unwrap_or_default();
        step.checked_sub(1).and_then(|at| efforts.get(at)).cloned().unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CLAUDE: ProviderKind = ProviderKind::ClaudeCode;
    const CODEX: ProviderKind = ProviderKind::Codex;

    fn model(value: &str, name: &str, efforts: &[&str]) -> Model {
        Model { value: value.into(), name: name.into(), says: format!("About {name}"), efforts: efforts.iter().map(|word| (*word).to_owned()).collect(), ..Model::default() }
    }

    fn choice(kind: ProviderKind, model: &str, effort: &str) -> Choice {
        Choice { kind, model: model.into(), effort: effort.into() }
    }

    fn offers() -> Offers {
        let claude = vec![
            Model { mark: Mark::Own, ..model("large", "Large 2", &["low", "high"]) },
            model("small", "Small 2", &[]),
            Model { is_older: true, ..model("large-1", "Large 1", &["low"]) },
        ];
        let codex = vec![Model { mark: Mark::Recommended, own_effort: "medium".into(), ..model("gpt-a", "GPT A", &["medium", "xhigh"]) }];
        let ready = |models, says: &str| Offer { says: says.into(), is_ready: true, models, ..Offer::default() };
        Offers {
            programs: vec![
                (CLAUDE, ready(claude, "2.1")),
                (CODEX, ready(codex, "0.180")),
                (ProviderKind::Local, Offer { says: "Not installed".into(), ..Offer::default() }),
            ],
            used: vec![choice(CODEX, "gpt-a", "xhigh"), choice(CLAUDE, "gone", "")],
            now: Some(choice(CLAUDE, "", "")),
            has_project: true,
            ..Offers::default()
        }
    }

    /// The names, those of a head with a sign in front.
    fn names(rows: &Rows) -> Vec<String> {
        rows.rows.iter().map(|row| if row.is_head { format!("# {}", row.name) } else { row.name.clone() }).collect()
    }

    fn row<'a>(rows: &'a Rows, name: &str) -> &'a PaletteRow {
        rows.rows.iter().rfind(|row| row.name == name).expect("a row")
    }

    #[test]
    fn the_models_stand_below_their_program_and_those_used_last_on_top() {
        let mut offers = offers();
        let rows = offers.rows("");
        assert_eq!(names(&rows), ["# Last Used", "GPT A", "gone", "# Claude Code", "Large 2", "Small 2", "Show Older", "# Codex", "GPT A", "# Local", "Set Up Local AI\u{2026}"]);
        assert_eq!((rows.rows[1].note.as_str(), rows.rows[1].says.as_str()), ("Extra High", "Codex"));
        assert_eq!(rows.targets[&rows.rows[1].id], Target::Takes(choice(CODEX, "gpt-a", "xhigh")));
        assert_eq!((row(&rows, "Large 2").tag.as_str(), row(&rows, "GPT A").tag.as_str()), ("Default", "Recommended"));
        assert!(row(&rows, "Large 2").sign.is_some() && row(&rows, "Small 2").sign.is_none(), "the chat has the default");
        assert_eq!(row(&rows, "Local").says, "Not installed");
        offers.open.insert(CLAUDE);
        assert!(names(&offers.rows("")).iter().any(|name| name == "Large 1"));
        offers.open.clear();
        offers.now = Some(choice(CLAUDE, "large-1", ""));
        assert!(row(&offers.rows(""), "Large 1").sign.is_some(), "the one of the chat is always shown");
    }

    #[test]
    fn a_search_finds_older_models_and_takes_any_other_name() {
        let offers = offers();
        assert_eq!(names(&offers.rows("claude large")), ["# Claude Code", "Large 2", "Large 1"]);
        let rows = offers.rows("gpt-9-new");
        assert_eq!(names(&rows), ["# Other Model", "gpt-9-new", "gpt-9-new"]);
        let of_codex = rows.rows.iter().find(|row| row.says.starts_with("Codex")).expect("a row");
        assert_eq!(rows.targets[&of_codex.id], Target::Takes(choice(CODEX, "gpt-9-new", "")));
        let side = offers.side(&choice(CODEX, "gpt-9-new", ""));
        assert_eq!((side.title.as_str(), side.steps.len()), ("gpt-9-new", 0));
        let known = offers.rows("gpt-a");
        let typed: Vec<_> = known.rows.iter().filter(|row| row.id.starts_with("typed/")).map(|row| row.says.as_str()).collect();
        assert_eq!(typed, ["Claude Code, not in its list"], "Codex has it");
    }

    #[test]
    fn beside_a_model_stand_its_efforts() {
        let offers = offers();
        assert_eq!(offers.effort_of(CODEX, "gpt-a"), "xhigh", "as it was used last");
        let now = choice(CODEX, "gpt-a", "xhigh");
        let side = offers.side(&now);
        let steps: Vec<_> = side.steps.iter().map(|(name, says)| (name.as_str(), says.as_str())).collect();
        assert_eq!((steps, side.step), (vec![("Auto", "Medium"), ("Medium", ""), ("Extra High", "")], 2));
        assert_eq!([0, 1, 2].map(|step| offers.effort_at(&now, step)), ["", "medium", "xhigh"]);
        assert!(offers.side(&choice(CLAUDE, "small", "")).steps.is_empty(), "nothing to choose");
    }

    #[test]
    fn a_default_of_the_person_stands_before_that_of_the_program() {
        let mut offers = offers();
        let buttons = |offers: &Offers, choice: &Choice| offers.side(choice).buttons.into_iter().map(|(_, name)| name).collect::<Vec<_>>();
        let small = choice(CLAUDE, "small", "");
        assert_eq!(buttons(&offers, &small), ["For Claude Code", "For This Project"]);
        offers.programs[0].1.default = Some(small.clone());
        offers.project = Some(small.clone());
        let rows = offers.rows("");
        assert_eq!((row(&rows, "Large 2").tag.as_str(), row(&rows, "Small 2").tag.as_str()), ("", "Default"));
        assert_eq!(buttons(&offers, &small), ["Reset Program Default", "Reset Project Default"]);
        assert_eq!(buttons(&offers, &choice(CLAUDE, "large", "low")), ["For Claude Code", "For This Project"]);
        offers.has_project = false;
        assert_eq!(buttons(&offers, &small), ["Reset Program Default"]);
    }

    #[test]
    fn a_program_that_does_not_answer_says_why_and_is_asked_again() {
        let mut offers = offers();
        offers.used.clear();
        offers.programs.truncate(1);
        offers.programs[0].1 = Offer { is_ready: true, trouble: Some(Trouble::Loading), ..Offer::default() };
        assert_eq!(names(&offers.rows("")), ["# Claude Code", "Loading models"]);
        offers.programs[0].1.trouble = Some(Trouble::Failed("Not signed in to Claude Code".into()));
        let rows = offers.rows("");
        assert_eq!((rows.rows[1].name.as_str(), rows.rows[1].says.as_str()), ("Try Again", "Not signed in to Claude Code"));
        assert_eq!(rows.targets[&rows.rows[1].id], Target::Asks(CLAUDE));
    }

    #[test]
    fn a_model_is_kept_once_among_those_used_last() {
        let mut used = Vec::new();
        for at in 0..20 {
            remember(&mut used, choice(CODEX, &at.to_string(), ""));
        }
        remember(&mut used, choice(CODEX, "15", "high"));
        assert_eq!((used.len(), &used[0], used.iter().filter(|one| one.model == "15").count()), (KEPT, &choice(CODEX, "15", "high"), 1));
    }
}
