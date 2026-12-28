//! `project.hor` as rows on the page of the open project. Hex writes the file, as only it knows whether the file is open and not
//! saved. The rows show at once what was meant, and what the file says as soon as it is read again.
use crate::hidl_project::values::{
    ABILITIES, Change, Kind, Makes, Measured, Place, Row, Trouble, file, harmless, items, preset_of, presets,
};
use horizon_hidl::Value;
use horizon_ui::settings::{SettingKind, SettingsSource, UiSetting};
use std::{cell::RefCell, rc::Rc};

pub const PROJECT: &str = "Project · Name and Version";
pub const FILES: &str = "Project · Files in the Package";
pub const PACKAGES: &str = "Project · Packages";
pub const WORK: &str = "Scripts · While You Work";
const FINISHED_GAME: &str = "Scripts · In the Finished Game";
const FINISHED_PROGRAM: &str = "Scripts · In the Finished Program";
pub const MAY: &str = "Scripts · What Scripts May Do";

/// The rows that stand for several values, or for whether there is one.
const RUN_PRESET: &str = "run.how";
const BUILD_PRESET: &str = "build.for";
const LIMITS: &str = "project.limits";
const USES: &str = "project.uses";
const HISTORY: &str = "run.history";

/// The one thing a game can ask for, by the name that `uses` has for it.
const NET: &str = "net";

/// What stands beside the presets when the values are none of them.
const OWN: &str = "Your Own";
const ANYTHING: &str = "anything";
const CHOSEN: &str = "chosen";

/// What the file says, and what was changed on the page since.
#[derive(Default)]
pub struct ProjectFile {
    text: Option<String>,
    scenes: Vec<String>,
    makes: Makes,
    rows: Vec<Row>,
    trouble: Option<Trouble>,
    changes: Vec<Change>,
    /// Why what was typed last can't be written. It is said until something else is changed.
    refused: Option<String>,
    is_running: bool,
    measured: Option<Measured>,
}

impl ProjectFile {
    /// Takes what the file says now. Returns whether that is news.
    pub fn show(&mut self, text: Option<String>, scenes: Vec<String>) -> bool {
        // What was changed here is in the text by now.
        self.changes.clear();
        let is_same = self.text == text && self.scenes == scenes;
        if !is_same {
            self.refused = None;
        }
        let (rows, trouble) = text.as_deref().map(|text| file::read(text, &scenes)).unwrap_or_default();
        let is_news = !is_same || self.rows.iter().map(|row| &row.value).ne(rows.iter().map(|row| &row.value));
        self.makes = text.as_deref().map(file::makes).unwrap_or_default();
        (self.text, self.scenes, self.rows, self.trouble) = (text, scenes, rows, trouble);
        is_news
    }

    /// Whether the open project has a `project.hor`.
    pub fn is_there(&self) -> bool {
        self.text.is_some()
    }

    pub fn trouble(&self) -> Option<&Trouble> {
        self.trouble.as_ref()
    }

    pub fn measure(&mut self, is_running: bool, measured: Option<Measured>) -> bool {
        let is_news = self.is_running != is_running || self.measured != measured;
        (self.is_running, self.measured) = (is_running, measured);
        is_news
    }

    pub fn take_changes(&mut self) -> Vec<Change> {
        std::mem::take(&mut self.changes)
    }

    pub fn refused(&self) -> Option<&str> {
        self.refused.as_deref()
    }

    /// Somebody goes on to something else.
    pub fn forget_refused(&mut self) {
        self.refused = None;
    }

    /// The section that has the values of a place.
    pub fn section_of(&self, place: Place) -> &'static str {
        match (place, self.makes) {
            (Place::Project, _) => PROJECT,
            (Place::Build, Makes::Game) => FINISHED_GAME,
            (Place::Build, Makes::Program) => FINISHED_PROGRAM,
            _ => WORK,
        }
    }

    fn row(&self, key: &str) -> Option<&Row> {
        self.rows.iter().find(|row| row.key() == key)
    }

    /// The rows of the page. None while the file can't be read, since the usual values aren't those of the project.
    pub fn settings(&self) -> Vec<UiSetting> {
        if self.trouble.as_ref().is_some_and(|trouble| trouble.is_locked) {
            return vec![];
        }
        let mut settings = vec![];
        for place in Place::HALVES {
            settings.extend((self.makes == Makes::Game).then(|| self.preset_row(place)));
        }
        for row in self.rows.iter().filter(|row| row.is_shown()) {
            if row.kind == Kind::Abilities && self.makes != Makes::Game {
                let help = "A program may do everything on this computer that you may do. A choice narrows it down.";
                settings.push(
                    UiSetting::new(LIMITS, "It May Do", SettingKind::Choice, help)
                        .choices([ANYTHING, CHOSEN])
                        .choice_labels(["Everything", "Only What You Choose"])
                        .group(MAY)
                        .stays_here(),
                );
            }
            settings.push(self.setting(row));
        }
        settings
    }

    fn preset_row(&self, place: Place) -> UiSetting {
        let (key, title, help) = match place {
            Place::Build => (BUILD_PRESET, "Made For", "A choice sets the rows below."),
            _ => (RUN_PRESET, "How Scripts Run", "A choice sets the rows below. It counts from the next start of the game."),
        };
        let mut names: Vec<_> = presets(place).map(|preset| preset.label).collect();
        let mut helps: Vec<_> = presets(place).map(|preset| preset.what).collect();
        if preset_of(&self.rows, place).is_none() {
            names.push(OWN);
            helps.push("As the rows below say.");
        }
        UiSetting::new(key, title, SettingKind::Choice, help)
            .choices(names.iter().copied())
            .choice_labels(names.iter().copied())
            .choice_help(helps)
            .group(self.section_of(place))
            .stays_here()
    }

    fn setting(&self, row: &Row) -> UiSetting {
        let kind = match &row.kind {
            Kind::Words(_) | Kind::File(_) => SettingKind::Choice,
            Kind::Switch => SettingKind::Flag,
            Kind::Seconds { .. } | Kind::Megabytes { .. } | Kind::Number => SettingKind::Whole,
            Kind::Text | Kind::Name | Kind::Version | Kind::Function | Kind::Other => SettingKind::Text,
            Kind::Texts => SettingKind::List,
            Kind::Abilities if self.makes == Makes::Game => SettingKind::Flag,
            Kind::Abilities => SettingKind::Flags,
            Kind::Packages => SettingKind::Pairs,
        };
        let group = match &*row.name {
            "keep" => FILES,
            "dependencies" => PACKAGES,
            "uses" => MAY,
            "typing" => WORK,
            _ => self.section_of(row.place),
        };
        let mut setting = UiSetting::new(row.key(), &*row.label, kind, &*row.what).group(group).keywords("project.hor").stays_here();
        setting.advanced = row.is_more && row.is_usual();
        match &row.kind {
            Kind::Words(words) => {
                setting = setting
                    .choices(words.iter().map(|one| one.word))
                    .choice_labels(words.iter().map(|one| one.label))
                    .choice_help(words.iter().map(|one| one.what));
            }
            Kind::File(files) => {
                // A scene that is gone or stands elsewhere is still the one of the file.
                let own = row.value.as_str().filter(|own| !own.is_empty() && !files.iter().any(|file| file == own));
                let files: Vec<_> = files.iter().map(String::as_str).chain(own).collect();
                setting = setting.choices(files.iter().copied()).choice_labels(files);
            }
            Kind::Seconds { least, most } => setting = setting.range(*least as f32, *most as f32).step(10.0).unit("s"),
            Kind::Megabytes { least, most } => setting = setting.range(*least as f32, *most as f32).step(64.0).unit("MB"),
            Kind::Version => setting = setting.placeholder("0.1.0"),
            Kind::Abilities if self.makes == Makes::Game => {}
            Kind::Abilities => {
                setting = setting
                    .choices(ABILITIES.iter().map(|(name, _)| *name))
                    .choice_labels(ABILITIES.iter().map(|(_, label)| *label))
                    .depends_on_value(LIMITS, CHOSEN);
            }
            Kind::Packages => setting = setting.pair_placeholders("Package", "0.1.0"),
            Kind::Other => setting = setting.read_only(),
            Kind::Switch | Kind::Number | Kind::Text | Kind::Name | Kind::Function | Kind::Texts => {}
        }
        setting
    }

    fn get(&self, key: &str) -> Option<Value> {
        let preset = |place| Value::String(preset_of(&self.rows, place).map_or(OWN, |preset| preset.label).to_owned());
        match key {
            RUN_PRESET => Some(preset(Place::Run)),
            BUILD_PRESET => Some(preset(Place::Build)),
            LIMITS => Some(Value::String(if self.row(USES)?.value == Value::Null { ANYTHING } else { CHOSEN }.to_owned())),
            USES if self.makes == Makes::Game => Some(Value::Bool(items(&self.row(USES)?.value).any(|name| name == NET))),
            USES => Some(match &self.row(USES)?.value {
                Value::Null => Value::Array(vec![]),
                chosen => chosen.clone(),
            }),
            _ => {
                let row = self.row(key)?;
                // What the file has there means nothing, and the line under the row says so.
                if row.kind.takes(&row.value) { Some(row.value.clone()) } else { row.usual.clone() }
            }
        }
    }

    fn set(&mut self, key: &str, value: &Value) {
        self.refused = None;
        let place = match key {
            RUN_PRESET => Some(Place::Run),
            BUILD_PRESET => Some(Place::Build),
            _ => None,
        };
        if let Some(place) = place {
            let Some(preset) = presets(place).find(|preset| value.as_str() == Some(preset.label)) else { return };
            let values: Vec<_> = preset.values(&self.rows).map(|(row, value)| (row.key(), value)).collect();
            values.into_iter().for_each(|(key, value)| self.put(&key, value));
            return;
        }
        match key {
            LIMITS if value.as_str() == Some(CHOSEN) => {
                if self.row(USES).is_some_and(|row| row.value == Value::Null) {
                    self.put(USES, harmless());
                }
            }
            LIMITS => self.put(USES, Value::Null),
            USES if self.makes == Makes::Game => {
                // A name that means nothing in a game is for the person to take out, HIDL says what is wrong with it.
                let Some(row) = self.row(USES) else { return };
                let mut chosen: Vec<_> = items(&row.value).filter(|name| *name != NET).map(|name| Value::String(name.to_owned())).collect();
                chosen.extend((*value == Value::Bool(true)).then(|| Value::String(NET.to_owned())));
                let chosen = if chosen.is_empty() { Value::Null } else { Value::Array(chosen) };
                self.put(USES, chosen);
            }
            _ => self.put(key, value.clone()),
        }
    }

    fn put(&mut self, key: &str, value: Value) {
        let Some(row) = self.rows.iter_mut().find(|row| row.key() == key) else { return };
        if row.value == value {
            return;
        }
        if let Some(why) = row.kind.wrong(&value) {
            self.refused = Some(why);
            return;
        }
        self.changes.push(row.changed_to(&value));
        (row.value, row.wrong) = (value, None);
    }

    /// What stands under a row beside its explanation.
    pub fn status(&self, key: &str) -> Option<String> {
        let row = self.row(key)?;
        if let Some(wrong) = &row.wrong {
            return Some(wrong.to_string());
        }
        if key != HISTORY || !self.is_running {
            return None;
        }
        let wanted = row.value.as_f64().unwrap_or_default();
        Some(self.measured.map_or_else(|| "The running game keeps nothing. A change counts from its next start.".to_owned(), |measured| measured.said(wanted)))
    }

    pub fn has_status(&self) -> bool {
        self.is_running || self.rows.iter().any(|row| row.wrong.is_some())
    }

    /// Why a row does nothing now.
    pub fn is_off(&self, key: &str) -> Option<String> {
        let (half, name) = key.split_once('.')?;
        let history = self.row(&format!("{half}.history")).filter(|_| name == "history_memory")?;
        (history.value == Value::Number(0.0)).then(|| "nothing is kept".to_owned())
    }
}

/// Whether a row on the page of a project is one of `project.hor`.
pub fn is_key(key: &str) -> bool {
    ["project.", "run.", "build."].iter().any(|start| key.starts_with(start))
}

pub struct ProjectSource {
    file: Rc<RefCell<ProjectFile>>,
    rows: Vec<UiSetting>,
}

impl ProjectSource {
    pub fn new(file: Rc<RefCell<ProjectFile>>) -> Self {
        let rows = file.borrow().settings();
        Self { file, rows }
    }
}

impl SettingsSource for ProjectSource {
    fn section(&self) -> &str {
        "project"
    }

    fn settings(&self) -> &[UiSetting] {
        &self.rows
    }

    fn get(&self, key: &str) -> Option<Value> {
        self.file.borrow().get(key)
    }

    /// Only what has a usual value can differ from it. Nothing puts back the name of a project or what it needs.
    fn is_modified(&self, key: &str) -> bool {
        let file = self.file.borrow();
        if key == USES && file.makes == Makes::Game {
            return file.get(key) == Some(Value::Bool(true));
        }
        file.row(key).is_some_and(|row| !row.is_usual())
    }

    fn set(&mut self, key: &str, value: Value) {
        self.file.borrow_mut().set(key, &value);
    }

    fn reset(&mut self, key: &str) {
        let usual = self.default_value(key);
        if let Some(usual) = usual {
            self.file.borrow_mut().set(key, &usual);
        }
    }

    fn default_value(&self, key: &str) -> Option<Value> {
        let file = self.file.borrow();
        if key == USES && file.makes == Makes::Game { Some(Value::Bool(false)) } else { file.row(key)?.usual.clone() }
    }
}
