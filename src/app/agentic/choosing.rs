//! Which model works in a chat and how much it thinks: the list to choose from, what a new chat begins with, and what was used last.
//!
//! The rows are made by [`crate::agentic::picker`]. The list stands above the button it belongs to, or where Hex shows its other
//! lists if a shortcut opened it.

use std::collections::BTreeMap;

use horizon::layout::Style;
use horizon::prelude::{Origin, Rect, vec2};
use horizon::ui::Action;
use horizon::ui::palette::CommandPalette;
use horizon_ui::look::space;
use serde::{Deserialize, Serialize};

use super::*;
use crate::agentic::models::Mark;
use crate::agentic::picker::{Choice, FOR_PROGRAM, FOR_PROJECT, Offer, Offers, Target, remember};
use crate::app::HexApp;
use crate::app::navigation::list_place;
use crate::editor::write_note;

/// How wide the list is, how many rows it shows, and the least height above a button in which it is still useful.
const WIDE: f32 = 680.0;
const ROWS: usize = 22;
const LEAST: f32 = 320.0;
/// The file is written by Hex and stays small. A larger one isn't read.
const LARGEST: u64 = 256 * 1024;
/// The programs in the order of the list. Those that can't be used come last.
const ORDER: [ProviderKind; 4] = [ProviderKind::ClaudeCode, ProviderKind::Codex, ProviderKind::Antigravity, ProviderKind::Local];

/// What stays from one run of Hex to the next.
#[derive(Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Kept {
    /// The newest first.
    used: Vec<Choice>,
    /// The defaults a person set, by program and by the folder of a project.
    programs: BTreeMap<String, Choice>,
    projects: BTreeMap<String, Choice>,
}

/// The open list.
struct Open {
    widget: WidgetId,
    previous_focus: Option<WidgetId>,
    targets: HashMap<String, Target>,
    /// The programs whose older models are shown.
    older: HashSet<ProviderKind>,
    offers: Offers,
    /// What stands beside the rows, and the row it was taken from.
    chosen: Choice,
    row: String,
}

#[derive(Default)]
pub(super) struct Choosing {
    kept: Kept,
    /// What was chosen while no chat was there.
    next: Option<Choice>,
    open: Option<Open>,
}

impl Choosing {
    /// The next chat is there, and has what was chosen for it.
    pub(super) fn has_begun(&mut self) {
        self.next = None;
    }

    pub(super) fn read(&mut self, file: &Path) {
        let fits = std::fs::metadata(file).is_ok_and(|about| about.len() <= LARGEST);
        let read = || serde_json::from_slice(&std::fs::read(file).ok()?).ok();
        self.kept = if fits { read().unwrap_or_default() } else { Kept::default() };
    }
}

/// Switches a default. The same one again takes it away, and so does what the program does by itself.
fn switch_default(kept: &mut BTreeMap<String, Choice>, key: &str, choice: &Choice, is_usual: bool) -> bool {
    if is_usual || kept.get(key) == Some(choice) {
        kept.remove(key);
        return false;
    }
    kept.insert(key.to_owned(), choice.clone());
    true
}

impl HexApp {
    pub(super) fn agentic_choices_file() -> Option<PathBuf> {
        crate::app::session::rust_hex_data_dir().map(|folder| folder.join("agents").join("choices.json"))
    }

    fn agentic_keep_choices(&self) {
        // Without the file only the defaults and the models used last are missing in the next run.
        if let Some(file) = Self::agentic_choices_file()
            && let Ok(text) = serde_json::to_vec_pretty(&self.agentic_state.choosing.kept)
        {
            let _ = write_note(&file, &text);
        }
    }

    fn agentic_project_key(&self) -> Option<String> {
        self.primary_root().map(|root| root.to_string_lossy().into_owned())
    }

    /// What a chat with this program begins with. An empty model is whichever the program takes by itself.
    pub(super) fn agentic_default_of(&self, kind: ProviderKind) -> Choice {
        let own = self.agentic_state.choosing.kept.programs.get(kind.id()).cloned();
        own.unwrap_or(Choice { kind, model: String::new(), effort: String::new() })
    }

    /// What the next chat begins with: what was just chosen, the default of the project, or that of the program used last.
    pub(super) fn agentic_first_choice(&self) -> Choice {
        let state = &self.agentic_state;
        let is_missing = |kind| state.providers.iter().any(|info| info.kind == kind && matches!(info.status, ProviderStatus::Missing(_)));
        let of_project = self.agentic_project_key().and_then(|key| state.choosing.kept.projects.get(&key));
        let chosen = state.choosing.next.as_ref().or(of_project.filter(|choice| !is_missing(choice.kind)));
        chosen.cloned().unwrap_or_else(|| self.agentic_default_of(state.default_provider.unwrap_or(ProviderKind::Local)))
    }

    /// What the chat in front works with, or what the next one will.
    fn agentic_now(&self) -> Choice {
        let of_chat = |chat: &Chat| Choice { kind: chat.provider, model: chat.model.clone(), effort: chat.effort.clone() };
        self.agentic_state.fleet.selected_chat().map_or_else(|| self.agentic_first_choice(), of_chat)
    }

    /// Whether the model of a choice knows its effort. What it doesn't know isn't sent.
    fn agentic_knows_effort(&self, choice: &Choice) -> bool {
        self.agentic_state.models.efforts(choice.kind, &choice.model).contains(&choice.effort)
    }

    /// What a program hears of the effort of a chat. Nothing, when the model doesn't know it.
    pub(super) fn agentic_effort(&self, chat: &Chat) -> String {
        let choice = Choice { kind: chat.provider, model: chat.model.clone(), effort: chat.effort.clone() };
        if self.agentic_knows_effort(&choice) { choice.effort } else { String::new() }
    }

    fn agentic_local_model(&self) -> Model {
        let value = self.settings.borrow().local_ai_chat_model.clone();
        let name = if value.is_empty() { "Local model".to_owned() } else { value.clone() };
        Model { value, name, ..Model::default() }
    }

    /// The model and the effort on the button. An effort that nobody chose isn't named.
    pub(super) fn agentic_model_labels(&self) -> (String, String) {
        let now = self.agentic_now();
        if now.kind == ProviderKind::Local {
            return (self.agentic_local_model().name, String::new());
        }
        let uses = self.agentic_state.fleet.selected_chat().map_or("", |chat| chat.uses.as_str());
        let effort = if self.agentic_knows_effort(&now) { effort_name(&now.effort) } else { String::new() };
        (self.agentic_state.models.called(now.kind, &now.model, uses), effort)
    }

    /// Has the chat in front work with this model. A program that didn't take part in it gets a chat of its own.
    pub(super) fn agentic_take(&mut self, choice: Choice) {
        let state = &mut self.agentic_state;
        state.default_provider = Some(choice.kind);
        state.dirty = true;
        let Some(chat) = state.fleet.selected.and_then(|id| state.fleet.chat_mut(id)) else {
            state.choosing.next = Some(choice);
            return;
        };
        if chat.provider != choice.kind && !chat.messages.is_empty() {
            state.choosing.next = Some(choice);
            self.agentic_new_chat();
            return;
        }
        if chat.provider != choice.kind || chat.model != choice.model {
            chat.uses.clear();
        }
        (chat.provider, chat.model, chat.effort) = (choice.kind, choice.model, choice.effort);
        if !chat.mode.is_for(choice.kind) {
            chat.mode = PermissionMode::default();
        }
        self.agentic_save_chats();
    }

    /// Everything that can be chosen now.
    fn agentic_offers(&self, older: HashSet<ProviderKind>) -> Offers {
        let state = &self.agentic_state;
        let now = self.agentic_now();
        let has_said = state.fleet.selected_chat().is_some_and(|chat| !chat.messages.is_empty());
        let offer = |kind: ProviderKind| {
            let info = state.providers.iter().find(|info| info.kind == kind)?;
            let is_ready = info.status.is_ready();
            let version = info.version.clone().filter(|_| is_ready).unwrap_or_else(|| if is_ready { String::new() } else { info.status.word().to_owned() });
            let is_other = is_ready && has_said && kind != now.kind;
            let says = [version.as_str(), if is_other { "in a new chat" } else { "" }].into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join(", ");
            let models = if kind == ProviderKind::Local { vec![self.agentic_local_model()] } else { state.models.of(kind).to_vec() };
            let default = state.choosing.kept.programs.get(kind.id()).cloned();
            Some((kind, Offer { says, is_ready, models, trouble: self.agentic_models_trouble(kind), default }))
        };
        let mut programs: Vec<_> = ORDER.into_iter().filter_map(offer).collect();
        programs.sort_by_key(|(_, offer)| !offer.is_ready);
        let project = self.agentic_project_key().and_then(|key| state.choosing.kept.projects.get(&key)).cloned();
        Offers { programs, used: state.choosing.kept.used.clone(), now: Some(now), open: older, project, has_project: self.primary_root().is_some() }
    }

    /// Opens the list above the button at `place`, or where the other lists stand.
    pub(super) fn agentic_open_models(&mut self, place: Option<Rect>) {
        if self.agentic_state.fleet.selected_chat().is_some_and(Chat::is_inside) {
            self.set_status("The model of an agent is chosen by its chat", false);
            return;
        }
        self.nav_close_picker();
        self.dawn_close_picker(true);
        self.shell_close_menus();
        self.agentic_look_for_providers();
        for kind in ORDER {
            self.agentic_ask_models(kind, false);
        }
        let mut list = CommandPalette::of_a_host("Search models").that_keeps_its_height().that_keeps_heads().with_most_rows(ROWS).with_width(WIDE);
        list.set_answers(false);
        list.set_empty("No models");
        list.set_foot([("\u{2191}\u{2193}", "Model"), ("\u{2190}\u{2192}", "Effort"), ("Enter", "Choose"), ("Esc", "Close")], "");

        let window = self.ui.viewport();
        let top = self.shell_frame_insets().top + space::STEP;
        let above = place.map(|place| (place.x, place.y - space::TIGHT)).filter(|(_, bottom)| bottom - top >= LEAST);
        let style = above.map_or_else(
            || list_place(self.shell_frame_insets().top, window),
            |(x, bottom)| Style {
                anchor: Origin::TopLeft,
                pivot: Some(Origin::BottomLeft),
                position: vec2(x.min(window.width - WIDE - space::STEP).max(space::STEP), bottom),
                max: vec2((window.width - space::STEP * 2.0).max(1.0), bottom - top),
                ..Style::default()
            },
        );
        let z = self.popup_next_z();
        let previous_focus = self.ui.focused();
        let widget = self.ui.add(list);
        self.ui.set_style(widget, style);
        self.ui.set_z(widget, z);
        self.ui.set_modal(widget, true);
        self.ui.set_keyboard_focus(Some(widget));
        let chosen = self.agentic_now();
        self.agentic_state.choosing.open =
            Some(Open { widget, previous_focus, targets: HashMap::new(), older: HashSet::new(), offers: Offers::default(), chosen, row: String::new() });
        self.agentic_fill_models();
        // It opens at the model that the chat has.
        let state = &self.agentic_state.choosing;
        if let Some(open) = &state.open
            && let Some(list) = self.ui.get_mut::<CommandPalette>(widget)
            && let Some(at) = list.rows().iter().position(|row| matches!(open.targets.get(&row.id), Some(Target::Takes(choice)) if open.offers.is_now(choice)))
        {
            list.choose(at);
        }
        self.agentic_went_to_model();
    }

    pub(in crate::app) fn agentic_models_open(&self) -> bool {
        self.agentic_state.choosing.open.is_some()
    }

    /// Closes the list and gives the keyboard back to what had it.
    pub(in crate::app) fn agentic_close_models(&mut self, restore_focus: bool) {
        let Some(open) = self.agentic_state.choosing.open.take() else { return };
        self.ui.dismiss(open.widget);
        if restore_focus {
            self.ui.set_keyboard_focus(open.previous_focus);
        }
    }

    /// The rows as they are now: something else was typed, or a program has said its models.
    pub(super) fn agentic_fill_models(&mut self) {
        let Some(older) = self.agentic_state.choosing.open.as_ref().map(|open| open.older.clone()) else { return };
        let offers = self.agentic_offers(older);
        let Some(open) = &mut self.agentic_state.choosing.open else { return };
        let Some(list) = self.ui.get_mut::<CommandPalette>(open.widget) else { return };
        let rows = offers.rows(list.query());
        list.set_rows(rows.rows);
        (open.targets, open.offers) = (rows.targets, offers);
        self.agentic_went_to_model();
    }

    /// Shows beside the rows what the chosen one is. What was set there for the same row stays.
    fn agentic_went_to_model(&mut self) {
        let Some(open) = &mut self.agentic_state.choosing.open else { return };
        let Some(list) = self.ui.get_mut::<CommandPalette>(open.widget) else { return };
        let row = list.chosen().map(|row| row.id.clone()).unwrap_or_default();
        if row != open.row
            && let Some(Target::Takes(choice)) = open.targets.get(&row)
        {
            (open.chosen, open.row) = (choice.clone(), row);
        }
        list.set_side(Some(open.offers.side(&open.chosen)));
    }

    /// What somebody does with the list. `true` when `widget` is the list.
    pub(in crate::app) fn agentic_models_action(&mut self, widget: WidgetId, action: &Action) -> bool {
        let Some(open) = self.agentic_state.choosing.open.as_mut().filter(|open| open.widget == widget) else { return false };
        match action {
            Action::Submitted(row) => {
                let Some(target) = open.targets.get(row).cloned() else { return true };
                match target {
                    // The effort beside it belongs to the row it was set for.
                    Target::Takes(choice) => {
                        let choice = if *row == open.row { open.chosen.clone() } else { choice };
                        self.agentic_close_models(true);
                        self.agentic_chose(choice);
                    }
                    Target::Older(kind) => {
                        if !open.older.remove(&kind) {
                            open.older.insert(kind);
                        }
                        self.agentic_fill_models();
                    }
                    Target::Asks(kind) => {
                        self.agentic_ask_models(kind, true);
                        self.agentic_fill_models();
                    }
                    Target::SetsUp => {
                        self.agentic_close_models(false);
                        self.agentic_open_local_page();
                    }
                }
            }
            Action::Changed => self.agentic_fill_models(),
            Action::Selected(_) => self.agentic_went_to_model(),
            Action::Custom(what) => match what.as_str() {
                "dismiss" => self.agentic_close_models(true),
                CommandPalette::STEPPED => {
                    let step = self.ui.get::<CommandPalette>(widget).and_then(CommandPalette::side).map_or(0, |side| side.step);
                    open.chosen.effort = open.offers.effort_at(&open.chosen, step);
                    self.agentic_went_to_model();
                }
                FOR_PROGRAM | FOR_PROJECT => {
                    let choice = open.chosen.clone();
                    self.agentic_use_as_default(&choice, what == FOR_PROJECT);
                    self.agentic_fill_models();
                }
                _ => {}
            },
            _ => {}
        }
        true
    }

    fn agentic_chose(&mut self, choice: Choice) {
        if !choice.model.is_empty() {
            remember(&mut self.agentic_state.choosing.kept.used, choice.clone());
            self.agentic_keep_choices();
        }
        self.agentic_take(choice);
    }

    /// Has the next chats with this program or in this project begin with a model, or no longer.
    fn agentic_use_as_default(&mut self, choice: &Choice, is_for_project: bool) {
        let key = if is_for_project { self.agentic_project_key() } else { Some(choice.kind.id().to_owned()) };
        let Some(key) = key else { return };
        let state = &mut self.agentic_state;
        let model = state.models.named(choice.kind, &choice.model);
        let name = model.map_or(&choice.model, |model| &model.name).clone();
        // The program takes it anyway, and goes on with a newer one when it has another.
        let is_usual = !is_for_project && choice.effort.is_empty() && (choice.model.is_empty() || model.is_some_and(|model| model.mark == Mark::Own));
        let kept = &mut state.choosing.kept;
        let is_set = switch_default(if is_for_project { &mut kept.projects } else { &mut kept.programs }, &key, choice, is_usual);
        self.agentic_keep_choices();
        let whose = if is_for_project { "this project".to_owned() } else { choice.kind.title().to_owned() };
        let says = if is_set { format!("Default model for {whose}: {name}") } else { format!("Default model for {whose} reset") };
        self.set_status(says, false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::LaunchOptions;

    const CLAUDE: ProviderKind = ProviderKind::ClaudeCode;
    const CODEX: ProviderKind = ProviderKind::Codex;

    fn choice(kind: ProviderKind, model: &str, effort: &str) -> Choice {
        Choice { kind, model: model.to_owned(), effort: effort.to_owned() }
    }

    fn model(value: &str, efforts: &[&str]) -> Model {
        Model { value: value.to_owned(), name: value.to_uppercase(), efforts: efforts.iter().map(|word| (*word).to_owned()).collect(), ..Model::default() }
    }

    /// Hex with two programs that have said their models. None of them is started.
    fn hex() -> HexApp {
        let mut app = HexApp::new(LaunchOptions::default());
        let state = &mut app.agentic_state;
        (state.looked, state.limits_loaded) = (true, true);
        state.providers = [CLAUDE, CODEX].map(|kind| ProviderInfo { status: ProviderStatus::Ready, version: Some("2.0".to_owned()), ..ProviderInfo::checking(kind) }).to_vec();
        state.default_provider = Some(CLAUDE);
        state.models.learn(CLAUDE, vec![Model { mark: Mark::Own, ..model("a", &["low", "max"]) }, model("b", &[]), Model { is_older: true, ..model("c", &[]) }], None);
        state.models.learn(CODEX, vec![Model { mark: Mark::Recommended, ..model("x", &["high"]) }], None);
        app
    }

    fn list(app: &HexApp) -> &CommandPalette {
        let open = app.agentic_state.choosing.open.as_ref().expect("the list is open");
        app.ui.get::<CommandPalette>(open.widget).expect("the list")
    }

    fn rows(app: &HexApp) -> Vec<&str> {
        list(app).rows().iter().map(|row| row.name.as_str()).collect()
    }

    /// Goes to a row, and takes it if `takes`.
    fn go_to(app: &mut HexApp, name: &str, takes: bool) {
        let widget = app.agentic_state.choosing.open.as_ref().expect("the list is open").widget;
        let at = rows(app).iter().rposition(|row| *row == name).unwrap_or_else(|| panic!("no row {name}"));
        let id = list(app).rows()[at].id.clone();
        app.ui.get_mut::<CommandPalette>(widget).expect("the list").choose(at);
        assert!(app.agentic_models_action(widget, &Action::Selected(at)));
        if takes {
            app.agentic_models_action(widget, &Action::Submitted(id));
        }
    }

    fn does(app: &mut HexApp, what: &str) {
        let widget = app.agentic_state.choosing.open.as_ref().expect("the list is open").widget;
        app.agentic_models_action(widget, &Action::Custom(what.to_owned()));
    }

    #[test]
    fn a_model_is_chosen_from_the_list_with_its_effort() {
        let mut app = hex();
        assert_eq!(app.agentic_model_labels(), ("A".to_owned(), String::new()), "the program said that it takes this one");
        app.agentic_open_models(None);
        assert_eq!(rows(&app), ["Claude Code", "A", "B", "Show Older", "Codex", "X"]);
        assert_eq!(list(&app).chosen().map(|row| row.name.as_str()), Some("A"));
        go_to(&mut app, "X", false);
        let widget = app.agentic_state.choosing.open.as_ref().expect("open").widget;
        let mut side = list(&app).side().cloned().expect("a side");
        assert_eq!((side.title.as_str(), side.steps.len(), side.step), ("X", 2, 0));
        side.step = 1;
        app.ui.get_mut::<CommandPalette>(widget).expect("the list").set_side(Some(side));
        does(&mut app, CommandPalette::STEPPED);
        go_to(&mut app, "X", true);
        assert!(!app.agentic_models_open());
        assert_eq!(app.agentic_now(), choice(CODEX, "x", "high"), "the next chat has it");
        app.agentic_new_chat();
        let chat = app.agentic_state.fleet.selected_chat().expect("a chat");
        assert_eq!((chat.provider, chat.model.as_str(), app.agentic_effort(chat).as_str()), (CODEX, "x", "high"));
        assert_eq!(app.agentic_model_labels(), ("X".to_owned(), "High".to_owned()));
        app.agentic_open_models(None);
        assert_eq!(rows(&app)[..2], ["Last Used", "X"]);
        does(&mut app, "dismiss");
        assert!(!app.agentic_models_open());
        app.agentic_new_chat();
        assert_eq!(app.agentic_now(), choice(CODEX, "", ""), "it was meant for one chat");
    }

    #[test]
    fn a_program_that_took_no_part_in_a_chat_gets_one_of_its_own() {
        let mut app = hex();
        app.agentic_new_chat();
        let first = app.agentic_state.fleet.selected.expect("a chat");
        app.agentic_state.fleet.chat_mut(first).expect("the chat").messages.push(Message::new(Role::User, "Hello".to_owned(), 1));
        app.agentic_open_models(None);
        let head = |app: &HexApp, name: &str| list(app).rows().iter().find(|row| row.is_head && row.name == name).expect("a head").says.clone();
        assert_eq!((head(&app, "Claude Code"), head(&app, "Codex")), ("2.0".to_owned(), "2.0, in a new chat".to_owned()));
        go_to(&mut app, "B", true);
        assert_eq!((app.agentic_state.fleet.chats.len(), app.agentic_now()), (1, choice(CLAUDE, "b", "")));
        app.agentic_open_models(None);
        go_to(&mut app, "X", true);
        assert_eq!((app.agentic_state.fleet.chats.len(), app.agentic_now()), (2, choice(CODEX, "x", "")));
        let before = app.agentic_state.fleet.chat(first).expect("the chat");
        assert_eq!((before.provider, before.model.as_str()), (CLAUDE, "b"));
    }

    #[test]
    fn older_models_and_names_that_are_typed_can_be_chosen() {
        let mut app = hex();
        app.agentic_open_models(None);
        go_to(&mut app, "Show Older", true);
        assert_eq!(rows(&app)[..5], ["Claude Code", "A", "B", "C", "Hide Older"]);
        let widget = app.agentic_state.choosing.open.as_ref().expect("open").widget;
        app.ui.get_mut::<CommandPalette>(widget).expect("the list").set_query("new-9");
        app.agentic_models_action(widget, &Action::Changed);
        assert_eq!(rows(&app), ["Other Model", "new-9", "new-9"]);
        let id = list(&app).rows()[1].id.clone();
        app.agentic_models_action(widget, &Action::Submitted(id));
        assert_eq!(app.agentic_model_labels().0, "new-9");
        assert_eq!(app.agentic_now(), choice(CLAUDE, "new-9", ""));
    }

    #[test]
    fn a_default_is_set_and_taken_away_again() {
        let mut app = hex();
        app.agentic_open_models(None);
        go_to(&mut app, "B", false);
        does(&mut app, FOR_PROGRAM);
        assert_eq!(app.status.message, "Default model for Claude Code: B");
        let tag = |app: &HexApp, name: &str| list(app).rows().iter().rfind(|row| row.name == name).expect("a row").tag.clone();
        assert_eq!((tag(&app, "A"), tag(&app, "B"), tag(&app, "X")), (String::new(), "Default".to_owned(), "Recommended".to_owned()));
        assert_eq!(app.agentic_first_choice(), choice(CLAUDE, "b", ""));
        does(&mut app, FOR_PROGRAM);
        assert_eq!((app.status.message.as_str(), app.agentic_first_choice()), ("Default model for Claude Code reset", choice(CLAUDE, "", "")));
        // What the program does by itself is no default of Hex, or it would stay behind when the program has a newer one.
        go_to(&mut app, "A", false);
        does(&mut app, FOR_PROGRAM);
        assert!(app.agentic_state.choosing.kept.programs.is_empty());
    }

    #[test]
    fn defaults_and_models_used_last_are_there_in_the_next_run() {
        let folder = tempfile::tempdir().expect("a folder");
        let file = folder.path().join("choices.json");
        let kept = Kept {
            used: vec![choice(CODEX, "x", "high")],
            programs: BTreeMap::from([(CLAUDE.id().to_owned(), choice(CLAUDE, "b", ""))]),
            projects: BTreeMap::from([("game".to_owned(), choice(CODEX, "x", ""))]),
        };
        std::fs::write(&file, serde_json::to_vec(&kept).expect("text")).expect("written");
        let mut choosing = Choosing::default();
        choosing.read(&file);
        assert_eq!(choosing.kept, kept);
        std::fs::write(&file, "{ broken").expect("written");
        choosing.read(&file);
        assert_eq!(choosing.kept, Kept::default());
    }
}
