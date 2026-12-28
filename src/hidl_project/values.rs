//! What `project.hor` says of a project, as its page in the settings shows it: what it is, and how its scripts are compiled and run
//! while somebody works on it and in a finished build.
//!
//! The file holds only what differs from the usual values, and what every project has its own of, such as its name.

pub mod file;

use std::rc::Rc;

use hidl_compiler::packages::{Purpose, Settings};
use horizon_hidl::{Value, write_value};
use hidl_syntax::data;

/// The part of `project.hor` a value stands in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    /// The block `run`, for whoever works on the project.
    Run,
    /// The block `build`, for what is given away.
    Build,
    /// The project itself, for both.
    Project,
}

impl Place {
    pub const HALVES: [Self; 2] = [Self::Run, Self::Build];

    /// What the key of a value begins with.
    const fn word(self) -> &'static str {
        match self {
            Self::Run => "run",
            Self::Build => "build",
            Self::Project => "project",
        }
    }
}

/// What a project is made into.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Makes {
    /// It begins with a scene, and the engine plays it.
    Game,
    /// It begins with a function.
    Program,
    /// Others use its code, as with a library or an extension.
    #[default]
    Code,
}

/// A word of the file, with what the page says for it and what it does.
#[derive(Clone, Debug, PartialEq)]
pub struct Word {
    pub word: &'static str,
    pub label: &'static str,
    pub what: &'static str,
}

/// What a program may do outside of itself, by the names that `uses` has for it.
pub const ABILITIES: &[(&str, &str)] = &[
    ("ui", "Open windows"),
    ("clock", "Know the time"),
    ("entropy", "Random numbers"),
    ("fs", "Files and folders"),
    ("net", "Network"),
    ("process", "Start other programs"),
    ("env", "Environment variables"),
    ("ffi", "Libraries that aren't HIDL"),
];
/// Those that reach nothing of the computer. A program that is held to a choice begins with them.
pub const HARMLESS: [&str; 3] = ["ui", "clock", "entropy"];

/// How a value is written in the file.
#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    Words(&'static [Word]),
    /// One of these files, by its path in the project.
    File(Vec<String>),
    Switch,
    /// A time in whole seconds. None at all is off.
    Seconds { least: u32, most: u32 },
    Megabytes { least: u32, most: u32 },
    Number,
    /// A text in quotes.
    Text,
    /// What a project is called, a text in quotes too. HIDL doesn't take every one.
    Name,
    /// Three numbers without quotes, as in `0.1.0`.
    Version,
    /// A function by its full name.
    Function,
    /// Texts in brackets.
    Texts,
    /// Names without quotes in brackets, out of [`ABILITIES`].
    Abilities,
    /// Packages, each with the version it has to have.
    Packages,
    /// Changed only in the file.
    Other,
}

const TYPES: &[Word] = &[
    Word { word: "loose", label: "Loose", what: "Nothing has to have a type, and a wrong one shows when the line runs." },
    Word { word: "checked", label: "Checked", what: "A wrong type is found before the line runs, wherever the type is known." },
    Word { word: "strict", label: "Strict", what: "Everything has a type, and a name nobody knows is an error." },
];
const CODES: &[Word] = &[
    Word { word: "machine", label: "Machine Code", what: "The scripts become machine code before they run." },
    Word {
        word: "interpreted",
        label: "Step by Step",
        what: "Many times slower. It shows whether a mistake is in the script or in the compiler.",
    },
];

fn is_version(text: &str) -> bool {
    let mut parts = text.split('.');
    let mut number = || parts.next().is_some_and(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()) && part.parse::<u32>().is_ok());
    number() && number() && number() && parts.next().is_none()
}

/// Why HIDL doesn't take `name` for a project, if it doesn't.
pub fn wrong_name(name: &str) -> Option<String> {
    let is_letter = |letter: char| letter.is_ascii_alphanumeric() || letter == '_';
    let is_right = name.starts_with(is_letter) && name.chars().all(|letter| is_letter(letter) || matches!(letter, '-' | ' '));
    (!is_right).then(|| "The name of a HIDL project has letters from a to z, numbers, blanks, - and _, and begins with a letter or a number.".to_owned())
}

fn is_name(text: &str) -> bool {
    let mut letters = text.chars();
    letters.next().is_some_and(|first| first.is_alphabetic() || first == '_') && letters.all(|letter| letter.is_alphanumeric() || letter == '_')
}

/// A single value as it stands in the file.
fn literal<T>(text: &str, take: impl FnOnce(&data::Value<'_>) -> Option<T>) -> Option<T> {
    let source = format!("one {{ one: {text} }}");
    let read = data::read(&source).ok()?;
    take(&read.entries.first()?.item.value)
}

fn texts<'a>(of: impl IntoIterator<Item = &'a str>) -> Value {
    Value::Array(of.into_iter().map(|text| Value::String(text.to_owned())).collect())
}

/// The texts of a list.
pub fn items(value: &Value) -> impl Iterator<Item = &str> {
    let items = if let Value::Array(items) = value { items.as_slice() } else { &[] };
    items.iter().filter_map(Value::as_str)
}

impl Kind {
    /// The value of a text from the file, if it is one of this kind.
    pub fn read(&self, text: &str) -> Option<Value> {
        let text = text.trim();
        let word = |text: &str| Value::String(text.to_owned());
        let number = |number: u32| Value::Number(f64::from(number));
        match self {
            Self::Words(words) => words.iter().find(|one| one.word == text).map(|one| word(one.word)),
            Self::Switch => text.parse().ok().map(Value::Bool),
            Self::Seconds { .. } => {
                let (digits, unit) = text.split_at(text.find(|c: char| !c.is_ascii_digit())?);
                let digits = digits.parse::<u32>().ok()?;
                // A time that isn't in whole seconds is shown as the file has it.
                match unit {
                    "s" => Some(number(digits)),
                    "ms" if digits % 1000 == 0 => Some(number(digits / 1000)),
                    _ => None,
                }
            }
            Self::Megabytes { .. } | Self::Number => text.parse().ok().map(number),
            Self::Text | Self::Name | Self::File(_) => literal(text, |value| if let data::Value::Text(text) = value { Some(word(text)) } else { None }),
            Self::Version => is_version(text).then(|| word(text)),
            Self::Function => (text.contains('.') && text.split('.').all(is_name)).then(|| word(text)),
            Self::Texts => literal(text, |value| {
                let data::Value::List(items) = value else { return None };
                let one = |item: &data::Item<'_>| if let data::Value::Text(text) = &item.value { Some(word(text)) } else { None };
                Some(Value::Array(items.iter().map(one).collect::<Option<_>>()?))
            }),
            Self::Abilities => literal(text, |value| {
                let data::Value::List(items) = value else { return None };
                let one = |item: &data::Item<'_>| match &item.value {
                    data::Value::Name(name) if ABILITIES.iter().any(|(known, _)| known == name) => Some(word(name)),
                    _ => None,
                };
                Some(Value::Array(items.iter().map(one).collect::<Option<_>>()?))
            }),
            Self::Packages => {
                let inside = text.strip_prefix('{')?.strip_suffix('}')?;
                let one = |entry: &str| {
                    let (name, version) = entry.split_once(':')?;
                    let (name, version) = (name.trim(), version.trim());
                    (is_name(name) && is_version(version)).then(|| (name.to_owned(), word(version)))
                };
                let entries = inside.split(',').map(str::trim).filter(|entry| !entry.is_empty());
                Some(Value::Object(entries.map(one).collect::<Option<_>>()?))
            }
            Self::Other => Some(word(text)),
        }
    }

    /// The text of a value for the file.
    pub fn written(&self, value: &Value) -> String {
        match (self, value) {
            (Self::Text | Self::Name | Self::File(_), Value::String(_)) => write_value(value),
            (Self::Seconds { .. }, Value::Number(number)) => format!("{number}s"),
            (Self::Texts, Value::Array(_)) => format!("[{}]", items(value).map(|one| write_value(&Value::String(one.to_owned()))).collect::<Vec<_>>().join(", ")),
            (Self::Abilities, Value::Array(_)) => format!("[{}]", items(value).collect::<Vec<_>>().join(", ")),
            (Self::Packages, Value::Object(packages)) => {
                let one = |(name, version): &(String, Value)| format!("{name}: {}", version.as_str().unwrap_or_default());
                format!("{{ {} }}", packages.iter().map(one).collect::<Vec<_>>().join(", "))
            }
            (_, Value::String(text)) => text.clone(),
            (_, value) => write_value(value),
        }
    }

    /// Why nothing of this kind can be written so, in words for whoever typed it.
    pub fn wrong(&self, value: &Value) -> Option<String> {
        let text = value.as_str().unwrap_or_default();
        match (self, value) {
            (Self::Name, _) => wrong_name(text),
            (Self::Version, _) if !is_version(text) => Some("A version is three numbers, as in 0.1.0".to_owned()),
            (Self::Function, _) if self.read(text).is_none() => {
                Some("It takes the full name of a function, such as Yard.main".to_owned())
            }
            (Self::Packages, Value::Object(packages)) => packages.iter().find_map(|(name, version)| {
                if !is_name(name) {
                    return Some(format!("{name:?} can't be the name of a package"));
                }
                let is_right = version.as_str().is_some_and(is_version);
                (!is_right).then(|| format!("{name} needs a version of three numbers, as in 0.1.0"))
            }),
            _ => None,
        }
    }

    /// Whether a value is one of this kind. The page can only show those.
    pub fn takes(&self, value: &Value) -> bool {
        match self {
            Self::Switch => matches!(value, Value::Bool(_)),
            Self::Seconds { .. } | Self::Megabytes { .. } | Self::Number => matches!(value, Value::Number(_)),
            Self::Texts => matches!(value, Value::Array(_)),
            Self::Abilities => matches!(value, Value::Array(_) | Value::Null),
            Self::Packages => matches!(value, Value::Object(_)),
            Self::Words(words) => value.as_str().is_some_and(|text| words.iter().any(|one| one.word == text)),
            Self::File(_) | Self::Text | Self::Name | Self::Version | Self::Function | Self::Other => matches!(value, Value::String(_)),
        }
    }

    /// What a project has that says nothing of it.
    fn nothing(&self) -> Value {
        match self {
            Self::Switch => Value::Bool(false),
            Self::Seconds { .. } | Self::Megabytes { .. } | Self::Number => Value::Number(0.0),
            Self::Texts => Value::Array(vec![]),
            // Without a word about it a program may do everything.
            Self::Abilities => Value::Null,
            Self::Packages => Value::Object(vec![]),
            _ => Value::String(String::new()),
        }
    }
}

/// A value of the file with what the page says of it.
#[derive(Clone, Debug)]
pub struct Row {
    pub place: Place,
    /// Its name in the block, such as `history` or `options.cheats`.
    pub name: Rc<str>,
    pub label: Rc<str>,
    pub what: Rc<str>,
    pub kind: Kind,
    /// What counts without anything in the file. None for what is only this project's own, which nothing puts back.
    pub usual: Option<Value>,
    pub value: Value,
    /// What is wrong with the value in the file.
    pub wrong: Option<Rc<str>>,
    /// Only shown under "Advanced", unless it differs from the usual value.
    pub is_more: bool,
    /// Whether it does something for what the project is made into. If not, it is only shown when the file has it.
    counts: bool,
    pub is_written: bool,
}

impl Row {
    fn new(place: Place, name: &str, label: &str, kind: Kind, what: &str) -> Self {
        let usual = usual_value(place, name);
        let value = usual.clone().unwrap_or_else(|| kind.nothing());
        let (name, label, what) = (name.into(), label.into(), what.into());
        Self { place, name, label, what, kind, usual, value, wrong: None, is_more: false, counts: true, is_written: false }
    }

    fn only_if(self, counts: bool) -> Self {
        Self { counts, ..self }
    }

    fn more(self) -> Self {
        Self { is_more: true, ..self }
    }

    /// What the page and the change log of a test call it, such as `run.history`.
    pub fn key(&self) -> String {
        format!("{}.{}", self.place.word(), self.name)
    }

    pub fn is_usual(&self) -> bool {
        self.usual.as_ref().is_none_or(|usual| *usual == self.value)
    }

    pub fn is_shown(&self) -> bool {
        self.counts || self.is_written || self.wrong.is_some()
    }

    /// The change of the file that gives it another value. What is the usual one again goes out of the file, and so does what says
    /// nothing any more.
    pub fn changed_to(&self, value: &Value) -> Change {
        let is_gone = match &self.usual {
            Some(usual) => usual == value,
            None => *value == self.kind.nothing() && &*self.name != "name",
        };
        Change { place: self.place, name: self.name.clone(), text: (!is_gone).then(|| self.kind.written(value)) }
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
        Place::Project => {
            return match name {
                "typing" => Some(Value::String("checked".to_owned())),
                "loading_screen" => Some(Value::Bool(true)),
                _ => None,
            };
        }
    });
    let number = |number: u64| Value::Number(number as f64);
    Some(match name {
        "code" => Value::String(settings.code.name().to_owned()),
        "history" => number(settings.history.as_secs()),
        "history_memory" => number(settings.history_memory.into()),
        "snapshots" => Value::Bool(settings.snapshots),
        "debug" => Value::Bool(settings.debug),
        "deny_warnings" => Value::Bool(settings.deny_warnings),
        "test_limit" => number(settings.test_limit.as_secs()),
        _ => return None,
    })
}

/// Every value of a project that says nothing yet, in the order of the page. `scenes` are the files a game can begin with.
pub fn usual(makes: Makes, options: &[ProjectOption], scenes: &[String]) -> Vec<Row> {
    let is_game = makes == Makes::Game;
    let on = |name, label, what| Row::new(Place::Project, name, label, Kind::Text, what);
    let mut rows = vec![
        Row::new(
            Place::Project,
            "name",
            "Name",
            Kind::Name,
            if is_game { "What it is called. It is also the title of the window of the game." } else { "What it is called." },
        ),
        Row::new(Place::Project, "version", "Version", Kind::Version, "Three numbers. The first is for changes that break what others have built on it."),
        on("authors", "Made By", "Who made it."),
        Row::new(Place::Project, "entry_scene", "Begins With", Kind::File(scenes.to_vec()), "The scene the game begins with.").only_if(is_game),
        Row::new(Place::Project, "entry", "Begins With", Kind::Function, "The function the program begins with, by its full name.")
            .only_if(makes == Makes::Program),
        on(
            "save_folder",
            "Folder of Saved Games",
            "Where a player's progress is kept. Without one the name and the maker decide, so give it one before either of them changes.",
        )
        .only_if(is_game),
        Row::new(Place::Project, "loading_screen", "Loading Screen", Kind::Switch, "Shown until the first 3D scene is loaded.").only_if(is_game),
        on("loading_image", "Loading Screen Image", "A PNG, JPEG or Aseprite file in place of the Horizon logo, such as assets/loading.png.").only_if(is_game),
        on("loading_color", "Loading Screen Color", "The background of the loading screen, such as #101014.").only_if(is_game),
        Row::new(
            Place::Project,
            "keep",
            "Also in the Package",
            Kind::Texts,
            "What scenes and scripts name is found by itself. This adds files that nothing names, such as assets/music/**.",
        )
        .only_if(is_game),
        Row::new(Place::Project, "dependencies", "Packages", Kind::Packages, "The packages this one needs, each with its version."),
    ];
    let test_limit = Row::new(
        Place::Run,
        "test_limit",
        "Longest Test",
        Kind::Seconds { least: 1, most: 3600 },
        "A test that isn't done by then fails.",
    );
    let half = |place: Place| {
        let is_run = place == Place::Run;
        let history = if is_run {
            "How far back the timeline and Step Back reach. With 0 nothing is kept, and a mistake may not show its variables."
        } else {
            "0 is right for players. For testers it shows what came before a mistake."
        };
        let mut rows = vec![];
        if !is_run {
            let (label, what) = match makes {
                Makes::Game => (
                    "Stop at a Mistake",
                    "A mistake in a script stops the game and is shown. Without it the call is left out and the game goes on as well as it can.",
                ),
                _ => ("For Testers", "The program can tell by profile.debug that it is being tested."),
            };
            rows.push(Row::new(place, "debug", label, Kind::Switch, what));
        }
        rows.extend([
            Row::new(place, "history", "Going Back in Time", Kind::Seconds { least: 0, most: 600 }, history).only_if(is_game),
            Row::new(place, "history_memory", "Memory for It", Kind::Megabytes { least: 1, most: 65_536 }, "When it is full, the oldest seconds go.")
                .only_if(is_game),
            Row::new(
                place,
                "snapshots",
                "Snapshots",
                Kind::Switch,
                "The running game can be saved under a name and loaded again. Each one takes memory, a large scene a few MB.",
            )
            .only_if(is_game),
        ]);
        if is_run {
            rows.push(test_limit.clone());
        } else {
            rows.push(Row::new(place, "deny_warnings", "Warnings Stop the Build", Kind::Switch, "So that none of them is overlooked."));
        }
        rows.extend(options.iter().map(|option| {
            let what = if option.what.is_empty() { "An option of this project." } else { &option.what };
            let row = Row::new(place, &format!("options.{}", option.name), &option.name, option.kind.clone(), what);
            Row { usual: Some(option.value.clone()), value: option.value.clone(), ..row }
        }));
        let code = Row::new(place, "code", "How Scripts Are Compiled", Kind::Words(CODES), "Machine code is right unless you look for a mistake in the compiler.");
        rows.push(code.more());
        // There is no finished program of what only others use.
        rows.into_iter().map(|row| if is_run || makes != Makes::Code { row } else { row.only_if(false) }).collect::<Vec<_>>()
    };
    rows.extend(half(Place::Run));
    rows.push(Row::new(Place::Project, "typing", "Types", Kind::Words(TYPES), "How exact the scripts have to be with types. What has a type runs faster."));
    rows.extend(half(Place::Build));
    // Web sockets are all that a game can ask for. The other names mean nothing there.
    let (label, what) = if is_game {
        ("Connect to Servers", "Over web sockets, as a game with players in several places needs it. Files, web pages, other programs and environment variables are closed to every game.")
    } else {
        ("Only These", "Everything else is refused while the program runs.")
    };
    rows.push(Row::new(Place::Project, "uses", label, Kind::Abilities, what).only_if(makes != Makes::Code));
    rows
}

/// A ready-made choice of values for one half of a game. What it doesn't name is left alone.
pub struct Preset {
    pub place: Place,
    pub label: &'static str,
    pub what: &'static str,
    values: &'static [(&'static str, &'static str)],
}

pub const PRESETS: &[Preset] = &[
    Preset {
        place: Place::Run,
        label: "Everything",
        what: "Remembers the last two minutes, in up to 1 GB.",
        values: &[("code", "machine"), ("history", "120s"), ("history_memory", "1024"), ("snapshots", "true")],
    },
    Preset {
        place: Place::Run,
        label: "Balanced",
        what: "Remembers the last half minute, in up to 256 MB.",
        values: &[("code", "machine"), ("history", "30s"), ("history_memory", "256"), ("snapshots", "true")],
    },
    Preset {
        place: Place::Run,
        label: "Full Speed",
        what: "Remembers nothing, so there is no step back in time.",
        values: &[("code", "machine"), ("history", "0s"), ("snapshots", "false")],
    },
    Preset {
        place: Place::Build,
        label: "Players",
        what: "Goes on after a mistake in a script, as well as it can.",
        values: &[("code", "machine"), ("debug", "false"), ("history", "0s"), ("snapshots", "false")],
    },
    Preset {
        place: Place::Build,
        label: "Testers",
        what: "Stops at a mistake and shows it, and Hex can go back to what came before.",
        values: &[("code", "machine"), ("debug", "true"), ("history", "30s"), ("history_memory", "256"), ("snapshots", "true")],
    },
];

pub fn presets(place: Place) -> impl Iterator<Item = &'static Preset> {
    PRESETS.iter().filter(move |preset| preset.place == place)
}

impl Preset {
    /// Its values with the rows they belong to.
    pub fn values<'a>(&'a self, rows: &'a [Row]) -> impl Iterator<Item = (&'a Row, Value)> {
        self.values.iter().filter_map(|(name, text)| {
            let row = rows.iter().find(|row| row.place == self.place && *row.name == **name)?;
            Some((row, row.kind.read(text)?))
        })
    }
}

/// The choice that the values of a half are, if they are one.
pub fn preset_of(rows: &[Row], place: Place) -> Option<&'static Preset> {
    presets(place).find(|preset| preset.values(rows).all(|(row, value)| row.value == value))
}

/// How the scripts of a half are run, in one sentence for other places.
pub fn in_short(rows: &[Row], place: Place, makes: Makes) -> String {
    if makes == Makes::Game
        && let Some(preset) = preset_of(rows, place)
    {
        return format!("The scripts run for {}. {}", preset.label, preset.what);
    }
    let own: Vec<_> = rows.iter().filter(|row| row.place == place && !row.is_usual()).map(|row| format!("\u{201c}{}\u{201d}", row.label)).collect();
    if own.is_empty() { "The scripts run as usual.".to_owned() } else { format!("The scripts run with values of your own for {}.", own.join(", ")) }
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
    /// What it holds, what that costs, and why it is less than was asked for.
    pub fn said(&self, wanted: f64) -> String {
        let megabytes = |bytes: u64| bytes as f64 / 1_048_576.0;
        let mut said = format!(
            "The running game holds {:.1} s in {:.0} of {:.0} MB. A tick takes {:.2} ms for it, {:.2} at most.",
            self.seconds,
            megabytes(self.bytes),
            megabytes(self.limit),
            self.mean_ms,
            self.longest_ms
        );
        let is_full = self.bytes as f64 > self.limit as f64 * 0.95;
        if is_full && f64::from(self.seconds) + 1.0 < wanted {
            said += &format!(" The memory is full before {wanted} s are reached.");
        }
        said
    }
}

/// Why the project can't be run or built. The buttons beside it mend it or go to the place.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Trouble {
    pub what: String,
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
    pub fn why(&self) -> String {
        format!("This project can't be run or built because of project.hor: {}", self.what)
    }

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
            (_, [one]) => format!("Take {one} Out"),
            (_, more) => format!("Take These {} Fields Out", more.len()),
        }
    }
}

/// One value that somebody changed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    pub place: Place,
    pub name: Rc<str>,
    /// Its text for the file. Nothing takes it out of there.
    pub text: Option<String>,
}

/// What may be done by a program that is held to a choice for the first time.
pub fn harmless() -> Value {
    texts(HARMLESS)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(makes: Makes) -> Vec<Row> {
        let cheats = ProjectOption { name: "cheats".into(), kind: Kind::Switch, value: Value::Bool(false), what: String::new() };
        usual(makes, &[cheats], &["scenes/Main.scene.hor".to_owned()])
    }

    #[test]
    fn what_is_written_is_read_again() {
        for row in rows(Makes::Game).iter().filter(|row| row.usual.is_some()) {
            assert_eq!(row.kind.read(&row.kind.written(&row.value)).as_ref(), Some(&row.value), "{}", row.name);
        }
        let packages = Value::Object(vec![("Shapes".into(), Value::String("1.2.0".into())), ("Maps".into(), Value::String("0.1.0".into()))]);
        for (kind, value, text) in [
            (Kind::Text, Value::String("Ada \"the\" first".into()), r#""Ada \"the\" first""#),
            (Kind::Name, Value::String("Back Yard".into()), r#""Back Yard""#),
            (Kind::Texts, texts(["assets/music/**", "readme.txt"]), r#"["assets/music/**", "readme.txt"]"#),
            (Kind::Abilities, texts(["fs", "net"]), "[fs, net]"),
            (Kind::Packages, packages, "{ Shapes: 1.2.0, Maps: 0.1.0 }"),
            (Kind::Version, Value::String("1.2.3".into()), "1.2.3"),
            (Kind::Function, Value::String("Yard.main".into()), "Yard.main"),
        ] {
            assert_eq!(kind.written(&value), text);
            assert_eq!(kind.read(text).as_ref(), Some(&value), "{text}");
            assert!(kind.takes(&value) && kind.wrong(&value).is_none(), "{text}");
        }
        let seconds = Kind::Seconds { least: 0, most: 600 };
        assert_eq!((seconds.read("120s"), seconds.read("2000ms")), (Some(Value::Number(120.0)), Some(Value::Number(2.0))));
        assert_eq!((seconds.read("1500ms"), seconds.read("30"), seconds.read("2min")), (None, None, None));
    }

    #[test]
    fn what_makes_no_sense_is_said_before_it_is_written() {
        let word = |text: &str| Value::String(text.to_owned());
        for wrong in ["1.2", "1.2.3.4", "1.a.3", "", "1.2.-3"] {
            assert!(Kind::Version.wrong(&word(wrong)).is_some(), "{wrong}");
        }
        // HIDL itself is asked, so that a name that Hex takes is one that it reads.
        for name in ["Back Yard", "2048", "_a-b", "", " Yard", "-a", "Ada's Yard", "Back \"Yard\"", "\u{dc}ber", "a.b", "a/b"] {
            let source = format!("project {{\n    name: {},\n}}\n", Kind::Name.written(&word(name)));
            let read = hidl_compiler::packages::parse_manifest(hidl_compiler::Module { path: "project.hor", source: &source });
            assert_eq!(Kind::Name.wrong(&word(name)).is_none(), read.is_ok(), "{name:?}");
        }
        assert!(Kind::Function.wrong(&word("main")).is_some() && Kind::Function.wrong(&word("src/app.hor")).is_some());
        let packages = |name: &str, version: &str| Value::Object(vec![(name.to_owned(), word(version))]);
        assert!(Kind::Packages.wrong(&packages("Shapes", "new")).is_some_and(|why| why.starts_with("Shapes")));
        assert!(Kind::Packages.wrong(&packages("my shapes", "1.0.0")).is_some());
    }

    /// Hex is for all kinds of projects, so none of them is told about what only a game has.
    #[test]
    fn only_a_game_is_asked_about_what_only_a_game_has() {
        let shown = |makes| rows(makes).iter().filter(|row| row.is_shown()).map(Row::key).collect::<Vec<_>>();
        let (game, program, code) = (shown(Makes::Game), shown(Makes::Program), shown(Makes::Code));
        for key in ["run.history", "run.snapshots", "build.history", "project.entry_scene", "project.save_folder", "project.loading_screen", "project.loading_image", "project.keep"] {
            assert!(game.iter().any(|one| one == key), "{key}");
            assert!(!program.iter().chain(&code).any(|one| one == key), "{key}");
        }
        let has_uses = |shown: &[String]| shown.iter().any(|one| one == "project.uses");
        assert!(has_uses(&program) && has_uses(&game) && !has_uses(&code));
        assert!(code.iter().all(|key| !key.starts_with("build.")), "{code:?}");
        for row in rows(Makes::Program).iter().chain(&rows(Makes::Code)).filter(|row| row.is_shown()) {
            assert!(!row.what.contains("game") && !row.what.contains("player") && !row.label.contains("Game"), "{}: {}", row.label, row.what);
        }
    }

    #[test]
    fn the_usual_values_are_a_choice_and_each_choice_stays_in_its_half() {
        let rows = rows(Makes::Game);
        let label = |place| preset_of(&rows, place).map(|preset| preset.label);
        assert_eq!((label(Place::Run), label(Place::Build)), (Some("Balanced"), Some("Players")));
        for preset in PRESETS {
            assert_eq!(preset.values(&rows).count(), preset.values.len(), "{}", preset.label);
            assert!(preset.values(&rows).all(|(row, _)| row.place == preset.place), "{}", preset.label);
        }
        assert_eq!(in_short(&rows, Place::Build, Makes::Game), "The scripts run for Players. Goes on after a mistake in a script, as well as it can.");
        assert_eq!(in_short(&rows, Place::Build, Makes::Program), "The scripts run as usual.");
    }

    #[test]
    fn what_is_usual_again_goes_out_of_the_file() {
        let rows = rows(Makes::Game);
        let row = |key: &str| rows.iter().find(|row| row.key() == key).expect(key);
        let text = |key: &str, value: Value| row(key).changed_to(&value).text;
        assert_eq!(text("run.history", Value::Number(120.0)).as_deref(), Some("120s"));
        assert_eq!(text("run.history", Value::Number(30.0)), None);
        assert_eq!(text("project.authors", Value::String(String::new())), None);
        assert_eq!(text("project.name", Value::String(String::new())).as_deref(), Some("\"\""), "a project keeps the field");
        assert_eq!(text("project.uses", Value::Null), None);
        assert_eq!(text("project.uses", Value::Array(vec![])).as_deref(), Some("[]"), "nothing at all isn't everything");
    }

    #[test]
    fn the_buttons_name_what_they_do() {
        let labels = |unknown: &[&str]| {
            let trouble = Trouble { unknown: unknown.iter().map(|name| (*name).to_owned()).collect(), ..Trouble::default() };
            trouble.helps().map(|help| help.label(&trouble)).collect::<Vec<_>>()
        };
        assert_eq!(labels(&[]), ["Open project.hor"]);
        assert_eq!(labels(&["run.histroy"]), ["Open project.hor", "Take run.histroy Out"]);
        assert_eq!(labels(&["a", "b"]), ["Open project.hor", "Take These 2 Fields Out"]);
        let better = Some(("run.histroy".to_owned(), "history".to_owned()));
        let trouble = Trouble { better, unknown: vec!["run.histroy".to_owned()], ..Trouble::default() };
        assert_eq!(trouble.helps().next().map(|help| help.label(&trouble)).as_deref(), Some("Change run.histroy to history"));
    }

    #[test]
    fn a_running_game_says_what_going_back_costs() {
        let measured = Measured { bytes: 255 << 20, limit: 256 << 20, seconds: 12.4, mean_ms: 0.31, longest_ms: 1.2 };
        let said = measured.said(20.0);
        assert!(said.starts_with("The running game holds 12.4 s in 255 of 256 MB. A tick takes 0.31 ms for it, 1.20 at most."), "{said}");
        assert!(said.ends_with("The memory is full before 20 s are reached."), "{said}");
        let measured = Measured { bytes: 100 << 20, ..measured };
        assert!(!measured.said(20.0).contains("full"), "the game hasn't run that long yet");
    }
}
