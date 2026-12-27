//! How the scripts of a project are compiled and run, with values of their own for playing in Hex and for a finished
//! build, and the window that shows both beside each other.
//!
//! `project.hor` holds the values in its blocks `run` and `build`, and only those that differ from the usual ones. The
//! window tells what was changed and shows what the file says.

pub mod file;

use std::cell::RefCell;
use std::rc::Rc;

use glam::Vec2;
use hidl_compiler::packages::{Purpose, Settings};
use horizon_core::Rect;
use horizon_graphics::{Canvas, Font};
use horizon_input::{Event, InputEvent, Key, MouseButton, Phase, ScrollUnit};
use horizon_ui::look::parts::{self, Face, Variant};
use horizon_ui::look::State;
use horizon_ui::motion::SmoothScroll;
use horizon_ui::{Cursor, EventCtx, Paint, Theme, Widget};

pub const WIDTH: f32 = 900.0;
pub const HEIGHT: f32 = 600.0;
/// From here on both halves stand beside each other.
const TWO_COLUMNS: f32 = 760.0;
const PAD: f32 = 18.0;
const ROW: f32 = 46.0;
const CONTROL: f32 = 26.0;
const FOOT: f32 = 100.0;

/// What the row of the history says while there is none.
const WITHOUT_HISTORY: &str = "Off. Without a history the variables of an error may be missing.";

/// The part of `project.hor` a value stands in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    /// The block `run`.
    Run,
    /// The block `build`.
    Build,
    /// The project itself, for both.
    Project,
}

impl Place {
    /// The two halves of the window.
    pub const HALVES: [Self; 2] = [Self::Run, Self::Build];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Run => "Editor",
            Self::Build => "Release build",
            Self::Project => "For both",
        }
    }

    fn next(self) -> Self {
        match self {
            Self::Run => Self::Build,
            Self::Build => Self::Project,
            Self::Project => Self::Run,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    /// One of the words of [`Kind::Words`].
    Word(Rc<str>),
    On(bool),
    Number(u32),
    /// What the window can't show as one of the others, as the file has it.
    Text(Rc<str>),
}

fn word(word: &str) -> Value {
    Value::Word(word.into())
}

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    /// The words of the file and what the window says for them.
    Words(Vec<(Rc<str>, Rc<str>)>),
    Switch,
    /// A time in whole seconds. None at all is off.
    Seconds { most: u32, step: u32 },
    Megabytes { least: u32, most: u32, step: u32 },
    Number,
    /// Changed only in the file.
    Text,
}

impl Kind {
    fn words(words: &[(&str, &str)]) -> Self {
        Self::Words(words.iter().map(|(word, label)| ((*word).into(), (*label).into())).collect())
    }

    /// The value of a text from the file, if it is one of this kind.
    pub fn read(&self, text: &str) -> Option<Value> {
        let text = text.trim();
        match self {
            Self::Words(words) => words.iter().find(|(word, _)| **word == *text).map(|(word, _)| Value::Word(word.clone())),
            Self::Switch => text.parse().ok().map(Value::On),
            Self::Seconds { .. } => {
                let (number, unit) = text.split_at(text.find(|c: char| !c.is_ascii_digit())?);
                let number = number.parse::<u32>().ok()?;
                // A time that isn't in whole seconds is shown as the file has it.
                match unit {
                    "s" => Some(Value::Number(number)),
                    "ms" if number % 1000 == 0 => Some(Value::Number(number / 1000)),
                    _ => None,
                }
            }
            Self::Megabytes { .. } => text.parse().ok().map(Value::Number),
            Self::Number => text.parse().ok().map(Value::Number),
            Self::Text => Some(Value::Text(text.into())),
        }
    }

    /// The text of a value for the file.
    pub fn written(&self, value: &Value) -> String {
        match (self, value) {
            (_, Value::Word(text) | Value::Text(text)) => text.to_string(),
            (_, Value::On(on)) => on.to_string(),
            (Self::Seconds { .. }, Value::Number(number)) => format!("{number}s"),
            (_, Value::Number(number)) => number.to_string(),
        }
    }

    fn within(&self, number: u32) -> Value {
        Value::Number(match self {
            Self::Seconds { most, .. } => number.min(*most),
            Self::Megabytes { least, most, .. } => number.clamp(*least, *most),
            _ => number,
        })
    }

    /// The value one step before or after.
    fn stepped(&self, value: &Value, up: bool) -> Value {
        match (self, value) {
            (Self::Words(words), _) if !words.is_empty() => {
                let at = words.iter().position(|(word, _)| *value == Value::Word(word.clone())).unwrap_or(0);
                let next = if up { (at + 1).min(words.len() - 1) } else { at.saturating_sub(1) };
                Value::Word(words[next].0.clone())
            }
            (Self::Switch, _) => Value::On(up),
            (Self::Seconds { .. } | Self::Megabytes { .. } | Self::Number, Value::Number(now)) => {
                let step = if let Self::Seconds { step, .. } | Self::Megabytes { step, .. } = self { *step } else { 1 };
                // From a number that was typed it goes to the next round one.
                self.within(if up { (now / step).saturating_add(1).saturating_mul(step) } else { now.saturating_sub(1) / step * step })
            }
            _ => value.clone(),
        }
    }

    const fn is_number(&self) -> bool {
        matches!(self, Self::Seconds { .. } | Self::Megabytes { .. } | Self::Number)
    }

    const fn unit(&self) -> &'static str {
        match self {
            Self::Seconds { .. } => " s",
            Self::Megabytes { .. } => " MB",
            _ => "",
        }
    }
}

/// A value of the window with what it says of it.
#[derive(Clone, Debug)]
pub struct Row {
    pub place: Place,
    /// Its name in the block, such as `history` or `options.cheats`.
    pub name: Rc<str>,
    pub label: Rc<str>,
    pub what: Rc<str>,
    /// What it costs, or nothing.
    pub cost: &'static str,
    pub kind: Kind,
    /// What counts without anything in the file.
    pub usual: Value,
    pub value: Value,
    /// What is wrong with the value in the file.
    pub wrong: Option<Rc<str>>,
    /// Only shown under "Advanced", unless it differs from the usual value.
    pub is_more: bool,
}

impl Row {
    fn new(place: Place, name: &str, label: &str, kind: Kind, what: &str, cost: &'static str) -> Self {
        let usual = usual_value(place, name).unwrap_or_else(|| Value::Text("".into()));
        let (name, label, what, value) = (name.into(), label.into(), what.into(), usual.clone());
        Self { place, name, label, what, cost, kind, usual, value, wrong: None, is_more: false }
    }

    fn is_plain(&self) -> bool {
        self.value == self.usual
    }
}

/// An option that the project has, with its value for a side that says nothing of it.
pub struct ProjectOption {
    pub name: String,
    pub kind: Kind,
    pub value: Value,
    /// What the project says of it.
    pub what: String,
}

/// What the language takes for a value that the file doesn't have.
fn usual_value(place: Place, name: &str) -> Option<Value> {
    let settings = Settings::usual(match place {
        Place::Run => Purpose::Run,
        Place::Build => Purpose::Build,
        Place::Project => return (name == "typing").then(|| word("checked")),
    });
    Some(match name {
        "code" => word(settings.code.name()),
        "history" => Value::Number(u32::try_from(settings.history.as_secs()).ok()?),
        "history_memory" => Value::Number(settings.history_memory),
        "snapshots" => Value::On(settings.snapshots),
        "debug" => Value::On(settings.debug),
        "deny_warnings" => Value::On(settings.deny_warnings),
        _ => return None,
    })
}

/// Every value with the usual one in it. The forms are those of `hidl_forms.md`, "How scripts are compiled and run".
pub fn usual(options: &[ProjectOption]) -> Vec<Row> {
    let code = |place| {
        let kind = Kind::words(&[("machine", "Native code"), ("interpreted", "Interpreter")]);
        let what = "The interpreter helps to find out whether an error is in the compiler.";
        let row = Row::new(place, "code", "Execution mode", kind, what, "The interpreter is many times slower");
        Row { is_more: true, ..row }
    };
    let on = |place, name, label, what, cost| Row::new(place, name, label, Kind::Switch, what, cost);
    let history = |place| {
        let kind = Kind::Seconds { most: 600, step: 10 };
        let what = "How far back the timeline and Step Back can go. It ends earlier when its memory is full.";
        Row::new(place, "history", "Time-travel debugging", kind, what, "A large scene takes longer for one tick in every second")
    };
    let memory = |place| {
        let kind = Kind::Megabytes { least: 1, most: 65_536, step: 64 };
        let what = "The most memory it takes to go back in time. When it is full, the oldest seconds go.";
        Row::new(place, "history_memory", "Memory limit", kind, what, "")
    };
    let snapshots = |place| {
        let what = "Whether snapshots of the game can be saved under a name and loaded again.";
        on(place, "snapshots", "Snapshots", what, "Each one takes memory, a large scene a few MB")
    };
    let mut rows = vec![
        history(Place::Run),
        memory(Place::Run),
        snapshots(Place::Run),
        on(
            Place::Build,
            "debug",
            "For testers",
            "An error in a script stops the game and shows it. Without this the call is left out and the game goes on.",
            "Not meant for players",
        ),
        on(Place::Build, "deny_warnings", "Warnings end the build", "The game is only built when its scripts have no warning left.", ""),
        history(Place::Build),
        memory(Place::Build),
        snapshots(Place::Build),
    ];
    for place in Place::HALVES {
        rows.extend(options.iter().map(|option| {
            let name = format!("options.{}", option.name);
            let what = if option.what.is_empty() { "An option of this project." } else { &option.what };
            let row = Row::new(place, &name, &option.name, option.kind.clone(), what, "");
            Row { usual: option.value.clone(), value: option.value.clone(), ..row }
        }));
        rows.push(code(place));
    }
    rows.push(Row::new(
        Place::Project,
        "typing",
        "Types",
        Kind::words(&[("loose", "Loose"), ("checked", "Checked"), ("strict", "Strict")]),
        "How exactly the scripts have to say what type a value has. What has a known type runs faster.",
        "",
    ));
    rows
}

/// A ready-made choice of values for one half. What it doesn't name is left alone.
pub struct Preset {
    pub place: Place,
    pub label: &'static str,
    pub what: &'static str,
    values: &'static [(&'static str, &'static str)],
}

pub const PRESETS: &[Preset] = &[
    Preset {
        place: Place::Run,
        label: "Debug everything",
        what: "Up to two minutes to go back to, in as much as 1 GB.",
        values: &[("code", "machine"), ("history", "120s"), ("history_memory", "1024"), ("snapshots", "true")],
    },
    Preset {
        place: Place::Run,
        label: "Balanced",
        what: "Half a minute to go back to.",
        values: &[("code", "machine"), ("history", "30s"), ("history_memory", "256"), ("snapshots", "true")],
    },
    Preset {
        place: Place::Run,
        label: "Full speed",
        what: "Nothing is remembered, so there is no way back.",
        values: &[("code", "machine"), ("history", "0s"), ("snapshots", "false")],
    },
    Preset {
        place: Place::Build,
        label: "For players",
        what: "Goes on after an error in a script, as well as it can.",
        values: &[("code", "machine"), ("debug", "false"), ("history", "0s"), ("snapshots", "false")],
    },
    Preset {
        place: Place::Build,
        label: "For testers",
        what: "Stops at an error and shows it, and HexRS can go back in it.",
        values: &[("code", "machine"), ("debug", "true"), ("history", "30s"), ("history_memory", "256"), ("snapshots", "true")],
    },
];

/// The choice that the values of a half are, if they are one.
pub fn preset_of(rows: &[Row], place: Place) -> Option<usize> {
    let has = |name: &str, text: &str| {
        let row = rows.iter().find(|row| row.place == place && *row.name == *name);
        row.is_some_and(|row| row.kind.read(text).as_ref() == Some(&row.value))
    };
    PRESETS.iter().position(|preset| preset.place == place && preset.values.iter().all(|(name, text)| has(name, text)))
}

/// How a half is run, in one sentence for other places.
pub fn in_short(rows: &[Row], place: Place) -> String {
    if let Some(preset) = preset_of(rows, place).map(|at| &PRESETS[at]) {
        return format!("{}. {}", preset.label, preset.what);
    }
    let own = rows.iter().filter(|row| row.place == place && !row.is_plain());
    format!("Values of your own for {}", own.map(|row| format!("\u{201c}{}\u{201d}", row.label)).collect::<Vec<_>>().join(", "))
}

/// What a running game says of its history.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Measured {
    pub bytes: u64,
    /// The most it may take.
    pub limit: u64,
    pub seconds: f32,
    /// The time it takes in a tick, in the mean and at the most.
    pub mean_ms: f32,
    pub longest_ms: f32,
}

impl Measured {
    /// What it holds, what that costs, and why it is less than it was asked for.
    fn lines(&self, wanted: u32) -> [String; 3] {
        let megabytes = |bytes: u64| bytes as f64 / 1_048_576.0;
        let holds = format!(
            "Holds {:.1} s in {:.0} of {:.0} MB.",
            self.seconds,
            megabytes(self.bytes),
            megabytes(self.limit)
        );
        let costs = format!("A tick takes {:.2} ms for it, {:.2} at most.", self.mean_ms, self.longest_ms);
        let is_full = self.bytes as f64 > self.limit as f64 * 0.95;
        let is_less = is_full && self.seconds + 1.0 < wanted as f32;
        [holds, costs, if is_less { format!("The memory is full before {wanted} s are reached.") } else { String::new() }]
    }
}

/// Why the project can't be played or built. The buttons beside it mend it or go to the place.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Trouble {
    pub why: String,
    /// The fields that `project.hor` has and no project can have, such as `run.histroy`.
    pub unknown: Vec<String>,
    /// One of them, and the field it was most likely meant to be.
    pub better: Option<(String, String)>,
    /// Whether the file can't be read well enough to change a value in it.
    pub is_locked: bool,
    /// The place in the file, both from zero.
    pub line: usize,
    pub column: usize,
}

impl Trouble {
    pub fn helps(&self) -> impl Iterator<Item = Help> {
        let rename = self.better.is_some().then_some(Help::Rename);
        rename.into_iter().chain([Help::OpenFile]).chain((!self.unknown.is_empty()).then_some(Help::TakeUnknownOut))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Help {
    /// Gives a field the name it was meant to have.
    Rename,
    /// Goes to the mistake in `project.hor`.
    OpenFile,
    /// Takes the unknown fields out, with their values.
    TakeUnknownOut,
}

impl Help {
    pub fn label(self, trouble: &Trouble) -> String {
        match (self, &trouble.unknown[..]) {
            (Self::Rename, _) => trouble.better.as_ref().map(|(name, near)| format!("Change {name} to {near}")).unwrap_or_default(),
            (Self::OpenFile, _) => "Open project.hor".to_owned(),
            (_, [one]) => format!("Take {one} out"),
            (_, more) => format!("Take these {} fields out", more.len()),
        }
    }
}

/// One value that somebody changed.
#[derive(Clone, Debug, PartialEq)]
pub struct Change {
    pub place: Place,
    pub name: Rc<str>,
    /// Its text for the file. Nothing takes it out of there, as it is the usual one again.
    pub text: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Hit {
    Tab(Place),
    More(Place),
    Preset(usize),
    /// A word, a switch or the number itself, with the place of the word.
    Value(usize, usize),
    Step(usize, bool),
    Help(Help),
}

/// The window's contents.
pub struct ScriptRunsWindow {
    rows: Vec<Row>,
    /// The row the keyboard is in. Its half is the only one shown when there is no room for two.
    row: usize,
    half: Place,
    shows_more: bool,
    /// The digits typed so far for the number of the row.
    typed: Option<String>,
    hover: Option<Hit>,
    /// Whether the keys were used last, so that their place is shown.
    by_keys: bool,
    is_running: bool,
    measured: Option<Measured>,
    trouble: Option<Trouble>,
    helped: Option<Help>,
    changes: Vec<Change>,
    scroll: SmoothScroll,
    painted: RefCell<Painted>,
}

/// Where things were painted last.
#[derive(Default)]
struct Painted {
    hits: Vec<(Rect, Hit)>,
    /// The part that scrolls, and how far it can.
    area: Rect,
    most: f32,
    /// The top of the row of the keyboard in that part.
    row: f32,
}

impl Default for ScriptRunsWindow {
    fn default() -> Self {
        Self {
            rows: usual(&[]),
            row: 0,
            half: Place::Run,
            shows_more: false,
            typed: None,
            hover: None,
            by_keys: false,
            is_running: false,
            measured: None,
            trouble: None,
            helped: None,
            changes: vec![],
            scroll: SmoothScroll::new(),
            painted: RefCell::default(),
        }
    }
}

impl ScriptRunsWindow {
    /// What the project's file says.
    pub fn show(&mut self, rows: Vec<Row>, trouble: Option<Trouble>) {
        let now = self.rows.get(self.row).map(|row| (row.place, row.name.clone()));
        self.row = rows.iter().position(|row| now == Some((row.place, row.name.clone()))).unwrap_or(0);
        (self.rows, self.trouble) = (rows, trouble);
    }

    /// Whether a game runs, and what it says of its history. Answers whether that is news.
    pub fn measure_game(&mut self, is_running: bool, measured: Option<Measured>) -> bool {
        let is_news = self.is_running != is_running || self.measured != measured;
        (self.is_running, self.measured) = (is_running, measured);
        is_news
    }

    pub fn open_at(&mut self, half: Place) {
        self.move_into(half);
        (self.typed, self.by_keys) = (None, false);
    }

    pub fn take_changes(&mut self) -> Vec<Change> {
        std::mem::take(&mut self.changes)
    }

    #[cfg(test)]
    pub(crate) fn test_step(&mut self, name: &str, up: bool) {
        let at = self.rows.iter().position(|row| *row.name == *name).expect("the row");
        self.step(at, up);
    }

    /// The button that was pressed beside what is wrong with the file.
    pub fn take_help(&mut self) -> Option<Help> {
        self.helped.take()
    }

    fn is_shown(&self, at: usize) -> bool {
        let row = &self.rows[at];
        !row.is_more || self.shows_more || !row.is_plain()
    }

    /// Whether the row can be changed and means anything beside the others.
    fn is_open(&self, at: usize) -> bool {
        let row = &self.rows[at];
        let is_off = |other: &Row| other.place == row.place && *other.name == *"history" && other.value == Value::Number(0);
        !self.is_locked() && !(*row.name == *"history_memory" && self.rows.iter().any(is_off))
    }

    fn is_locked(&self) -> bool {
        self.trouble.as_ref().is_some_and(|trouble| trouble.is_locked)
    }

    fn shown_in(&self, place: Place) -> impl Iterator<Item = usize> + '_ {
        (0..self.rows.len()).filter(move |at| self.rows[*at].place == place && self.is_shown(*at))
    }

    fn set(&mut self, at: usize, value: Value) {
        let is_open = self.is_open(at);
        let row = &mut self.rows[at];
        if !is_open || row.kind == Kind::Text || row.value == value {
            return;
        }
        (row.value, row.wrong) = (value, None);
        let text = (row.value != row.usual).then(|| row.kind.written(&row.value));
        self.changes.push(Change { place: row.place, name: row.name.clone(), text });
    }

    fn choose(&mut self, preset: usize) {
        let preset = &PRESETS[preset];
        for (name, text) in preset.values {
            let row = self.rows.iter().position(|row| row.place == preset.place && *row.name == **name);
            if let Some(at) = row
                && let Some(value) = self.rows[at].kind.read(text)
            {
                self.set(at, value);
            }
        }
    }

    fn step(&mut self, at: usize, up: bool) {
        self.typed = None;
        let row = &self.rows[at];
        self.set(at, row.kind.stepped(&row.value, up));
    }

    fn switch(&mut self, at: usize) {
        self.set(at, Value::On(self.rows[at].value != Value::On(true)));
    }

    /// Takes the digits that were typed as the number.
    fn end_typing(&mut self) {
        let typed = self.typed.take().and_then(|typed| typed.parse().ok());
        if let Some(number) = typed {
            self.set(self.row, self.rows[self.row].kind.within(number));
        }
    }

    fn move_to(&mut self, at: usize) {
        self.end_typing();
        self.row = at;
        if self.rows[at].place != Place::Project {
            self.half = self.rows[at].place;
        }
    }

    fn move_into(&mut self, place: Place) {
        let first = self.shown_in(place).next();
        if let Some(first) = first {
            self.move_to(first);
        }
        if place != Place::Project {
            self.half = place;
        }
    }

    fn press(&mut self, hit: Hit) {
        self.by_keys = false;
        match hit {
            Hit::Tab(half) => self.move_into(half),
            Hit::Help(help) => self.helped = Some(help),
            Hit::More(half) => {
                self.shows_more = !self.shows_more;
                self.move_into(half);
            }
            Hit::Preset(preset) => {
                self.move_into(PRESETS[preset].place);
                self.choose(preset);
            }
            Hit::Step(at, up) => {
                self.move_to(at);
                self.step(at, up);
            }
            Hit::Value(at, chosen) => {
                self.move_to(at);
                match &self.rows[at].kind {
                    Kind::Words(words) => self.set(at, Value::Word(words[chosen].0.clone())),
                    Kind::Switch => self.switch(at),
                    kind if kind.is_number() && self.is_open(at) => self.typed = Some(String::new()),
                    _ => {}
                }
            }
        }
    }

    fn key(&mut self, key: Key) -> bool {
        let is_switch = self.rows[self.row].kind == Kind::Switch;
        match key {
            Key::Up | Key::Down => {
                let shown: Vec<_> = self.shown_in(self.rows[self.row].place).collect();
                let now = shown.iter().position(|at| *at == self.row).unwrap_or(0);
                let next = if key == Key::Down { (now + 1).min(shown.len().saturating_sub(1)) } else { now.saturating_sub(1) };
                if let Some(next) = shown.get(next) {
                    self.move_to(*next);
                }
            }
            Key::Tab => self.move_into(self.rows[self.row].place.next()),
            Key::Left | Key::Right => {
                self.end_typing();
                self.step(self.row, key == Key::Right);
            }
            Key::Space if is_switch => self.switch(self.row),
            Key::Enter | Key::KeypadEnter if self.typed.is_some() => self.end_typing(),
            Key::Enter | Key::KeypadEnter if is_switch => self.switch(self.row),
            Key::Backspace if self.typed.is_some() => {
                self.typed.as_mut().and_then(String::pop);
            }
            // The next one closes the window.
            Key::Escape if self.typed.is_some() => self.typed = None,
            _ => return false,
        }
        self.by_keys = true;
        self.scroll_to_row();
        true
    }

    fn scroll_to_row(&mut self) {
        let painted = self.painted.get_mut();
        if self.rows[self.row].place != Place::Project {
            let (from, to) = (painted.row + ROW * 2.0 - painted.area.height, painted.row - ROW);
            let now = self.scroll.offset();
            self.scroll.set_offset(if now < from { from } else { now.min(to.max(0.0)) }, painted.most);
        }
    }

    fn type_text(&mut self, text: &str) -> bool {
        let digits: String = text.chars().filter(char::is_ascii_digit).collect();
        if !self.rows[self.row].kind.is_number() || !self.is_open(self.row) || digits.is_empty() {
            return false;
        }
        let typed = self.typed.get_or_insert_default();
        typed.push_str(&digits);
        typed.truncate(6);
        true
    }

    fn hit_at(&self, point: Vec2) -> Option<Hit> {
        self.painted.borrow().hits.iter().rev().find(|(rect, _)| rect.contains(point)).map(|(_, hit)| *hit)
    }

    /// Paints one half from `at` down and answers with where it ends.
    fn paint_half(&self, canvas: &mut Canvas, theme: &Theme, half: Place, at: Vec2, width: f32, painted: &mut Painted) -> f32 {
        let font = Font::ui();
        let (mut x, mut y) = (at.x, at.y);
        let chosen = preset_of(&self.rows, half);
        for (number, preset) in PRESETS.iter().enumerate().filter(|(_, preset)| preset.place == half) {
            let rect = Rect::new(x, y, font.measure(preset.label, 12.5).x + 24.0, 28.0);
            let hit = Hit::Preset(number);
            let variant = if chosen == Some(number) { Variant::Chosen } else { Variant::Secondary };
            let state = State::over(self.hover == Some(hit)).unless_off(self.is_locked());
            parts::button(canvas, &font, theme, rect, Face::text(preset.label), variant, state);
            painted.hits.push((rect, hit));
            x = rect.right() + 6.0;
        }
        let what = chosen.map_or("Values of your own.", |number| PRESETS[number].what);
        canvas.text(&font, what, Vec2::new(at.x, y + 35.0), 11.5, theme.muted);
        y += 62.0;

        for at_row in self.shown_in(half) {
            let row = &self.rows[at_row];
            let area = Rect::new(at.x, y, width, ROW);
            if at_row == self.row {
                painted.row = y - at.y;
            }
            self.paint_row(canvas, theme, at_row, area, painted);
            let is_off = *row.name == *"history" && row.value == Value::Number(0);
            let below = if is_off { WITHOUT_HISTORY } else { row.cost };
            match &row.wrong {
                Some(wrong) => canvas.clipped(area, |canvas| {
                    canvas.text(&font, wrong, Vec2::new(area.x, area.y + 27.0), 11.0, theme.danger);
                }),
                None => {
                    canvas.text(&font, below, Vec2::new(area.x, area.y + 27.0), 11.0, theme.muted);
                }
            }
            y += ROW;
            if half == Place::Run && *row.name == *"history" && self.is_running {
                let wanted = if let Value::Number(seconds) = row.value { seconds } else { 0 };
                let lines = match &self.measured {
                    Some(measured) => measured.lines(wanted),
                    None => ["The running game has no history.".to_owned(), "The variables of an error may be missing.".to_owned(), String::new()],
                };
                for line in lines.iter().filter(|line| !line.is_empty()) {
                    canvas.text(&font, line, Vec2::new(at.x, y), 11.5, theme.text);
                    y += 17.0;
                }
                y += 9.0;
            }
        }

        let label = if self.shows_more { "Hide advanced" } else { "Advanced" };
        let more = Rect::new(at.x - 8.0, y, font.measure(label, 12.0).x + 16.0, 24.0);
        let state = State::over(self.hover == Some(Hit::More(half)));
        parts::button(canvas, &font, theme, more, Face::text(label), Variant::Ghost, state);
        painted.hits.push((more, Hit::More(half)));
        more.bottom() + 8.0
    }

    /// The label of a row and what changes it.
    fn paint_row(&self, canvas: &mut Canvas, theme: &Theme, at: usize, area: Rect, painted: &mut Painted) {
        let font = Font::ui();
        let row = &self.rows[at];
        let is_open = self.is_open(at);
        if self.by_keys && self.row == at {
            canvas.rounded_rect(area.expand(4.0), 6.0, theme.accent.with_alpha(0.10));
        }
        canvas.text(&font, &row.label, Vec2::new(area.x, area.y + 5.0), 13.0, if is_open { theme.text } else { theme.muted });
        let mut right = area.right();
        // From the right to the left, so that they end in one line below each other.
        let mut button = |label: &str, width: f32, is_chosen: bool, hit: Hit| {
            let rect = Rect::new(right - width, area.y, width, CONTROL);
            let variant = if is_chosen { Variant::Chosen } else { Variant::Secondary };
            let state = State::over(self.hover == Some(hit)).unless_off(!is_open);
            parts::button(canvas, &font, theme, rect, Face::text(label), variant, state);
            painted.hits.push((rect, hit));
            right = rect.x - 3.0;
        };
        match (&row.kind, &row.value) {
            (Kind::Words(words), value) => {
                for (number, (word, label)) in words.iter().enumerate().rev() {
                    let is_chosen = *value == Value::Word(word.clone());
                    button(label, font.measure(label, 12.0).x + 18.0, is_chosen, Hit::Value(at, number));
                }
            }
            (Kind::Seconds { .. } | Kind::Megabytes { .. } | Kind::Number, value) => {
                let unit = row.kind.unit();
                let text = match (self.typed.as_ref().filter(|_| self.row == at), value) {
                    (Some(typed), _) => format!("{typed}|{unit}"),
                    (None, Value::Number(0)) if matches!(row.kind, Kind::Seconds { .. }) => "Off".to_owned(),
                    (None, value) => format!("{}{unit}", Kind::Number.written(value)),
                };
                button("+", CONTROL, false, Hit::Step(at, true));
                button(&text, 74.0, false, Hit::Value(at, 0));
                button("\u{2212}", CONTROL, false, Hit::Step(at, false));
            }
            (Kind::Text, value) => {
                let text = row.kind.written(value);
                let wide = font.measure(&text, 12.0).x.min(area.width * 0.5);
                let place = Rect::new(right - wide, area.y, wide, CONTROL);
                canvas.clipped(place, |canvas| {
                    canvas.text(&font, &text, Vec2::new(place.x, place.y + 5.0), 12.0, theme.muted);
                });
            }
            (Kind::Switch, value) => {
                let is_on = *value == Value::On(true);
                let rect = Rect::new(right - 36.0, area.y + 3.0, 36.0, 20.0);
                canvas.rounded_rect(rect, 10.0, if is_on && is_open { theme.accent } else { theme.field() });
                canvas.stroke_rect(rect, 10.0, 1.0, theme.line());
                let thumb = Vec2::new(if is_on { rect.right() - 10.0 } else { rect.x + 10.0 }, rect.center().y);
                canvas.circle(thumb, 7.0, if is_on && is_open { theme.background } else { theme.muted });
                painted.hits.push((rect.expand(4.0), Hit::Value(at, 0)));
            }
        }
    }

    /// The row that is explained at the foot.
    fn explained(&self) -> &Row {
        match self.hover {
            Some(Hit::Value(at, _) | Hit::Step(at, _)) if at < self.rows.len() => &self.rows[at],
            _ => &self.rows[self.row],
        }
    }
}

impl Widget for ScriptRunsWindow {
    fn focusable(&self) -> bool {
        true
    }

    fn accepts_text(&self) -> bool {
        true
    }

    fn accepts_scroll(&self) -> bool {
        true
    }

    fn measure(&self, _font: &Font, available: Vec2) -> Vec2 {
        available
    }

    fn tick(&mut self, ctx: &mut EventCtx, dt: f32) {
        let most = self.painted.get_mut().most;
        if self.scroll.tick(dt, most) {
            ctx.redraw();
        }
    }

    fn paint(&self, ctx: &mut Paint<'_>) {
        let (bounds, theme) = (ctx.bounds, ctx.theme);
        let canvas = &mut *ctx.canvas;
        let (font, strong) = (Font::ui(), Font::ui().semibold());
        let mut painted = Painted::default();
        let top = bounds.y + 14.0;
        let is_wide = bounds.width >= TWO_COLUMNS;
        let column = if is_wide { (bounds.width - PAD * 4.0) * 0.5 } else { bounds.width - PAD * 2.0 };
        let left = |half: Place| bounds.x + PAD + if is_wide && half == Place::Build { column + PAD * 2.0 } else { 0.0 };
        let mut x = bounds.x + PAD;
        for half in Place::HALVES {
            if is_wide {
                canvas.text(&strong, half.label(), Vec2::new(left(half), top), 15.0, theme.text);
                continue;
            }
            let tab = Rect::new(x, top - 4.0, font.measure(half.label(), 12.5).x + 24.0, 28.0);
            let variant = if self.half == half { Variant::Chosen } else { Variant::Ghost };
            let state = State::over(self.hover == Some(Hit::Tab(half)));
            parts::button(canvas, &font, theme, tab, Face::text(half.label()), variant, state);
            painted.hits.push((tab, Hit::Tab(half)));
            x = tab.right() + 6.0;
        }

        let foot = Rect::new(bounds.x, bounds.bottom() - FOOT, bounds.width, FOOT);
        let area = Rect::new(bounds.x, top + 30.0, bounds.width, (foot.y - top - 30.0).max(0.0));
        let above = painted.hits.len();
        let start = area.y + 4.0 - self.scroll.offset();
        let mut end = start;
        canvas.clipped(area, |canvas| {
            for half in Place::HALVES.into_iter().filter(|half| is_wide || *half == self.half) {
                end = end.max(self.paint_half(canvas, theme, half, Vec2::new(left(half), start), column, &mut painted));
            }
        });
        // What is scrolled away can't be pressed.
        let shown = painted.hits.split_off(above).into_iter().filter(|(rect, _)| area.contains(rect.center()));
        painted.hits.extend(shown.collect::<Vec<_>>());
        (painted.area, painted.most) = (area, (end - start - area.height).max(0.0));
        if is_wide {
            canvas.fill_rect(Rect::new(bounds.x + bounds.width * 0.5, top, 1.0, foot.y - top - 8.0), theme.line());
        }

        canvas.fill_rect(Rect::new(foot.x, foot.y, foot.width, 1.0), theme.line());
        for at in self.shown_in(Place::Project) {
            let row = Rect::new(foot.x + PAD, foot.y + 10.0, foot.width - PAD * 2.0, CONTROL);
            self.paint_row(canvas, theme, at, row, &mut painted);
        }
        let row = self.explained();
        let (what, when) = match &self.trouble {
            Some(trouble) => (trouble.why.as_str(), ""),
            None if self.is_running && row.place != Place::Build => (&*row.what, "It counts from the next start of the game."),
            None => (&*row.what, "It is saved in project.hor, for everybody who works on the project."),
        };
        if let Some(trouble) = &self.trouble {
            let mut x = foot.x + PAD;
            for (number, help) in trouble.helps().enumerate() {
                let label = help.label(trouble);
                let rect = Rect::new(x, foot.y + 68.0, font.measure(&label, 12.0).x + 20.0, CONTROL);
                let variant = if number == 0 { Variant::Primary } else { Variant::Secondary };
                let state = State::over(self.hover == Some(Hit::Help(help)));
                parts::button(canvas, &font, theme, rect, Face::text(&label), variant, state);
                painted.hits.push((rect, Hit::Help(help)));
                x = rect.right() + 6.0;
            }
        }
        let line = Rect::new(foot.x + PAD, foot.y + 44.0, foot.width - PAD * 2.0, 20.0);
        canvas.clipped(line, |canvas| {
            canvas.text(&font, what, Vec2::new(line.x, foot.y + 46.0), 12.0, theme.text);
        });
        canvas.text(&font, when, Vec2::new(foot.x + PAD, foot.y + 68.0), 11.5, theme.muted);
        *self.painted.borrow_mut() = painted;
    }

    fn cursor(&self, _bounds: Rect, point: Vec2) -> Option<Cursor> {
        self.hit_at(point).map(|_| Cursor::Pointer)
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) {
        let is_taken = match &event.event {
            InputEvent::Pointer(p) if p.phase == Phase::Move => {
                let hover = self.hit_at(p.position);
                std::mem::replace(&mut self.hover, hover) != hover
            }
            InputEvent::Pointer(p) if p.button == MouseButton::Left && p.phase == Phase::Down => {
                match self.hit_at(p.position) {
                    Some(hit) => self.press(hit),
                    None => self.end_typing(),
                }
                true
            }
            InputEvent::Scroll(scroll) => {
                let painted = self.painted.get_mut();
                let by = -scroll.pixels(Vec2::new(painted.area.width, painted.area.height)).y;
                if scroll.unit == ScrollUnit::Lines {
                    self.scroll.wheel(by, painted.most);
                } else {
                    self.scroll.pixel(by, painted.most);
                }
                true
            }
            InputEvent::Key { key, down: true, .. } => self.key(*key),
            InputEvent::Text(text) | InputEvent::Paste(text) => self.type_text(text),
            _ => false,
        };
        if is_taken {
            ctx.consume();
            ctx.redraw();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(window: &ScriptRunsWindow, place: Place, name: &str) -> usize {
        window.rows.iter().position(|row| row.place == place && *row.name == *name).expect(name)
    }

    /// What was changed, such as `Run history=60s`, or `Run history` for one that goes out of the file.
    fn told(window: &mut ScriptRunsWindow) -> String {
        let one = |change: Change| {
            let text = change.text.map(|text| format!("={text}")).unwrap_or_default();
            format!("{:?} {}{text}", change.place, change.name)
        };
        window.take_changes().into_iter().map(one).collect::<Vec<_>>().join(", ")
    }

    fn cheats() -> Vec<ProjectOption> {
        vec![ProjectOption { name: "cheats".into(), kind: Kind::Switch, value: Value::On(false), what: String::new() }]
    }

    #[test]
    fn the_usual_values_can_be_read_and_every_choice_is_known_again() {
        for row in usual(&cheats()) {
            assert_eq!(row.kind.read(&row.kind.written(&row.value)), Some(row.value), "{}", row.name);
        }
        let label = |place| preset_of(&usual(&[]), place).map(|at| PRESETS[at].label);
        assert_eq!((label(Place::Run), label(Place::Build)), (Some("Balanced"), Some("For players")));
        for (number, preset) in PRESETS.iter().enumerate() {
            let mut window = ScriptRunsWindow::default();
            window.choose(number);
            assert_eq!(preset_of(&window.rows, preset.place), Some(number));
            assert!(window.take_changes().iter().all(|change| change.place == preset.place), "the other half stays as it is");
        }
        let seconds = Kind::Seconds { most: 600, step: 10 };
        assert_eq!((seconds.read("120s"), seconds.read("2000ms")), (Some(Value::Number(120)), Some(Value::Number(2))));
        assert_eq!((seconds.read("1500ms"), seconds.read("30"), seconds.read("2min")), (None, None, None));
    }

    #[test]
    fn only_what_differs_is_written_and_the_usual_value_goes_out_again() {
        let mut window = ScriptRunsWindow::default();
        window.show(usual(&cheats()), None);
        window.press(Hit::Preset(1));
        assert_eq!(told(&mut window), "", "it was that already");
        window.press(Hit::Preset(0));
        assert_eq!(told(&mut window), "Run history=120s, Run history_memory=1024");
        window.press(Hit::Preset(1));
        assert_eq!(told(&mut window), "Run history, Run history_memory");
        let cheats = at(&window, Place::Build, "options.cheats");
        window.press(Hit::Value(cheats, 0));
        assert_eq!(told(&mut window), "Build options.cheats=true");

        window.show(usual(&[]), Some(Trouble { is_locked: true, ..Trouble::default() }));
        window.press(Hit::Preset(0));
        window.press(Hit::Value(at(&window, Place::Build, "debug"), 0));
        assert!(!window.type_text("5"));
        assert_eq!(told(&mut window), "");
        window.press(Hit::Help(Help::OpenFile));
        assert_eq!((window.take_help(), window.take_help()), (Some(Help::OpenFile), None));
    }

    #[test]
    fn a_number_is_typed_stepped_and_kept_in_its_range() {
        let mut window = ScriptRunsWindow::default();
        let history = at(&window, Place::Run, "history");
        window.move_to(history);
        let now = |window: &ScriptRunsWindow| window.rows[history].value.clone();
        for (typed, value) in [("37s", 37), ("9999", 600), ("0", 0), ("37", 37)] {
            assert!(window.type_text(typed) && window.key(Key::Enter));
            assert_eq!(now(&window), Value::Number(value));
        }
        assert!(window.key(Key::Right));
        assert_eq!(now(&window), Value::Number(40), "up to the next round one");
        assert!(window.key(Key::Left) && window.type_text("8") && window.key(Key::Escape));
        assert_eq!(now(&window), Value::Number(30), "what was typed is taken back");
        assert!(!window.key(Key::Escape), "the next one closes the window");
        assert!(window.type_text("5") && window.key(Key::Backspace) && window.key(Key::Enter));
        assert_eq!(now(&window), Value::Number(30), "nothing was typed");
    }

    #[test]
    fn the_memory_means_nothing_without_a_history() {
        let mut window = ScriptRunsWindow::default();
        let (of_run, of_build) = (at(&window, Place::Run, "history_memory"), at(&window, Place::Build, "history_memory"));
        window.press(Hit::Step(of_build, true));
        assert_eq!(told(&mut window), "", "a finished build has none by itself");
        window.press(Hit::Step(of_run, true));
        window.move_to(of_run);
        assert!(window.type_text("0") && window.key(Key::Enter));
        assert_eq!(told(&mut window), "Run history_memory=320, Run history_memory=1");
        window.press(Hit::Preset(2));
        window.move_to(of_run);
        assert!(!window.type_text("5"));
    }

    #[test]
    fn the_keys_reach_everything_that_is_shown() {
        let mut window = ScriptRunsWindow::default();
        window.open_at(Place::Build);
        assert_eq!(*window.rows[window.row].name, *"debug");
        assert!(window.key(Key::Space) && window.key(Key::Down) && window.key(Key::Down));
        assert_eq!(*window.rows[window.row].name, *"history");
        for _ in 0..9 {
            window.key(Key::Down);
        }
        assert_eq!(*window.rows[window.row].name, *"snapshots", "code is under Advanced");
        window.shows_more = true;
        window.key(Key::Down);
        assert_eq!((window.rows[window.row].place, &*window.rows[window.row].name), (Place::Build, "code"));
        window.key(Key::Right);
        window.shows_more = false;
        assert!(window.is_shown(window.row), "what isn't usual is never hidden");
        window.key(Key::Tab);
        assert_eq!(*window.rows[window.row].name, *"typing");
        assert_eq!(window.half, Place::Build, "a narrow window still shows the half it did");
        window.key(Key::Tab);
        assert_eq!(*window.rows[window.row].name, *"history");
    }

    #[test]
    fn only_fields_that_no_project_has_can_be_taken_out() {
        let labels = |unknown: &[&str]| {
            let trouble = Trouble { unknown: unknown.iter().map(|name| (*name).to_owned()).collect(), ..Trouble::default() };
            trouble.helps().map(|help| help.label(&trouble)).collect::<Vec<_>>()
        };
        assert_eq!(labels(&[]), ["Open project.hor"]);
        assert_eq!(labels(&["run.histroy"]), ["Open project.hor", "Take run.histroy out"]);
        assert_eq!(labels(&["a", "b"]), ["Open project.hor", "Take these 2 fields out"]);
        let better = Some(("run.histroy".to_owned(), "history".to_owned()));
        let trouble = Trouble { better, ..Trouble::default() };
        assert_eq!(trouble.helps().next().map(|help| help.label(&trouble)).as_deref(), Some("Change run.histroy to history"));
    }

    #[test]
    fn a_full_history_says_why_it_holds_less() {
        let megabytes = 1_048_576;
        let mut measured = Measured { bytes: 255 * megabytes, limit: 256 * megabytes, seconds: 12.4, mean_ms: 0.31, longest_ms: 1.2 };
        let [holds, costs, why] = measured.lines(20);
        assert_eq!(holds, "Holds 12.4 s in 255 of 256 MB.");
        assert_eq!(costs, "A tick takes 0.31 ms for it, 1.20 at most.");
        assert_eq!(why, "The memory is full before 20 s are reached.");
        measured.bytes = 90 * megabytes;
        assert_eq!(measured.lines(20)[2], "", "the game hasn't run that long yet");
    }

    /// In two columns at the smallest width that has them.
    #[test]
    fn the_words_fit_into_their_columns() {
        let font = Font::ui();
        let column = (TWO_COLUMNS - PAD * 4.0) * 0.5;
        for half in Place::HALVES {
            let presets = PRESETS.iter().filter(|preset| preset.place == half);
            let wide: f32 = presets.map(|preset| font.measure(preset.label, 12.5).x + 30.0).sum();
            assert!(wide - 6.0 <= column, "{wide}");
        }
        assert!(font.measure(WITHOUT_HISTORY, 11.0).x <= column);
        for preset in PRESETS {
            assert!(font.measure(preset.what, 11.5).x <= column, "{}", preset.what);
        }
        for row in usual(&cheats()) {
            assert!(font.measure(row.cost, 11.0).x <= column, "{}", row.cost);
            assert!(font.measure(&row.what, 12.0).x <= TWO_COLUMNS - PAD * 2.0, "{}", row.what);
            let control = match &row.kind {
                Kind::Words(words) => words.iter().map(|(_, label)| font.measure(label, 12.0).x + 21.0).sum(),
                kind if kind.is_number() => 132.0,
                _ => 36.0,
            };
            assert!(font.measure(&row.label, 13.0).x + 8.0 + control <= column, "{}", row.name);
        }
    }
}
