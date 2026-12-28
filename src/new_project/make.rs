//! Makes a project from the [table](super::table), without any window.

use std::fs;
use std::path::{Component, Path, PathBuf};

use include_dir::{Dir, include_dir};

use super::table::{ProjectType, Tool};
use crate::hidl_project::values::wrong_name;
use crate::hidl_project::{ProjectTemplate, TypingMode, scaffold_project};
use crate::vcs::repository::GitRepository;

static FILES: Dir<'_> = include_dir!("$CARGO_MANIFEST_DIR/src/new_project/files");
/// Every file of a template ends with it, so that no program takes one for a project of its own.
const TEMPLATE: &str = ".tpl";
/// More files than this in a folder aren't counted.
const COUNTED: usize = 1000;

/// What is asked for.
#[derive(Debug, Clone)]
pub struct Order {
    pub name: String,
    /// The folder of the project itself. It may be there already if nothing is in it.
    pub folder: PathBuf,
    /// The version of the language's tool, if it is there.
    pub tool_version: Option<String>,
    /// With a repository of Git.
    pub git: bool,
    /// Only for HIDL.
    pub namespace: String,
    pub typing: TypingMode,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Made {
    pub folder: PathBuf,
    /// The file to begin with.
    pub opens: Option<PathBuf>,
    /// The project is there, but this about it didn't work.
    pub but: Option<String>,
}

/// What is where a project shall go.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Place {
    /// Nothing, or a folder with nothing in it.
    Free,
    /// So many files and folders. `true` if there are more.
    Taken(usize, bool),
    AFile,
    /// It doesn't say where on the disk it is.
    NotWhole,
    /// The drive or the folder can't be read.
    Unreadable(String),
}

impl Place {
    #[must_use]
    pub fn of(folder: &Path) -> Self {
        if !folder.is_absolute() || folder.components().any(|part| part == Component::ParentDir) {
            return Self::NotWhole;
        }
        match fs::read_dir(folder) {
            Ok(inside) => match inside.take(COUNTED + 1).count() {
                0 => Self::Free,
                more => Self::Taken(more.min(COUNTED), more > COUNTED),
            },
            Err(_) if folder.is_file() => Self::AFile,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => match folder.ancestors().last() {
                Some(drive) if !drive.exists() => Self::Unreadable(format!("There is no {}.", drive.display())),
                _ => Self::Free,
            },
            Err(error) => Self::Unreadable(error.to_string()),
        }
    }

    /// Why nothing is made there.
    #[must_use]
    pub fn refusal(&self) -> Option<String> {
        Some(match self {
            Self::Free => return None,
            Self::Taken(1, _) => "There is something in it. Hex never writes over it.".to_owned(),
            Self::Taken(count, more) => {
                let more = if *more { "more than " } else { "" };
                format!("There are {more}{count} files in it. Hex never writes over them.")
            }
            Self::AFile => "There is a file with this name.".to_owned(),
            Self::NotWhole => "The folder has to be written from the beginning, such as D:\\Code\\my_project.".to_owned(),
            Self::Unreadable(why) => why.clone(),
        })
    }
}

/// A folder beside `folder` that is free, such as `coin_shop_2`.
#[must_use]
pub fn free_beside(folder: &Path) -> Option<PathBuf> {
    let name = folder.file_name()?.to_string_lossy().into_owned();
    (2..100).map(|number| folder.with_file_name(format!("{name}_{number}"))).find(|other| Place::of(other) == Place::Free)
}

/// The words of a name, in small letters and only with those that every language takes.
fn words_of(name: &str) -> Vec<String> {
    let words = name.split(|c: char| !c.is_ascii_alphanumeric()).filter(|word| !word.is_empty());
    words.map(str::to_ascii_lowercase).collect()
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
struct Names {
    name: String,
    words: Vec<String>,
}

impl Names {
    fn of(name: &str) -> Self {
        let mut words = words_of(name);
        let starts_right = words.first().is_some_and(|word| word.starts_with(|c: char| c.is_ascii_alphabetic()));
        if !starts_right {
            words.insert(0, "my".to_owned());
        }
        if words.len() == 1 && TAKEN.contains(&words[0].as_str()) {
            words.insert(0, "my".to_owned());
        }
        Self { name: name.trim().to_owned(), words }
    }

    fn pascal(&self) -> String {
        self.words.iter().map(|word| word[..1].to_ascii_uppercase() + &word[1..]).collect()
    }

    /// The name itself where it may be one of a project of HIDL, or its words.
    fn title(&self) -> String {
        let is_fine = words_of(&self.name) == self.words
            && self.name.starts_with(|c: char| c.is_ascii_alphanumeric())
            && self.name.chars().all(|c| c.is_ascii_alphanumeric() || " -_".contains(c));
        if is_fine { self.name.clone() } else { self.words.join(" ") }
    }

    fn get(&self, what: &str, tool_version: &str) -> Option<String> {
        Some(match what {
            "name" => self.name.clone(),
            "kebab" => self.words.join("-"),
            "ident" => self.words.join("_"),
            "flat" => self.words.concat(),
            "pascal" => self.pascal(),
            "title" => self.title(),
            "tool_version" => tool_version.to_owned(),
            _ => return None,
        })
    }

    /// `text` with what belongs between its double braces.
    fn fill(&self, text: &str, tool_version: &str) -> String {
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

/// The namespace that a project of HIDL gets from its name.
#[must_use]
pub fn namespace_of(name: &str) -> String {
    Names::of(name).pascal()
}

/// `10.0` of `10.0.402`, which is what a project is written for.
fn short(version: &str) -> String {
    version.split('.').take(2).collect::<Vec<_>>().join(".")
}

/// The paths of what a type is written from, as they will be called.
#[must_use]
pub fn files_of(one: &ProjectType, name: &str) -> Vec<String> {
    let names = Names::of(name);
    let mut paths: Vec<_> = templates(one).into_iter().map(|(path, _)| names.fill(path, "")).collect();
    paths.sort();
    paths
}

/// The paths and the texts that a type is written from, both with places to be filled.
fn templates(one: &ProjectType) -> Vec<(&'static str, &'static str)> {
    fn collect<'a>(folder: &'a Dir<'a>, found: &mut Vec<&'a include_dir::File<'a>>) {
        found.extend(folder.files());
        folder.dirs().for_each(|inner| collect(inner, found));
    }
    let Some(folder) = one.files.as_ref().and_then(|files| FILES.get_dir(files)) else { return Vec::new() };
    let mut found = Vec::new();
    collect(folder, &mut found);
    let in_it = |file: &'static include_dir::File<'static>| {
        let path = file.path().strip_prefix(folder.path()).ok()?.to_str()?;
        Some((path.strip_suffix(TEMPLATE)?, file.contents_utf8()?))
    };
    found.into_iter().filter_map(in_it).collect()
}

/// What was made so far, to be taken away again if the rest doesn't work. Nothing else is touched.
#[derive(Default)]
struct Traces {
    files: Vec<PathBuf>,
    folders: Vec<PathBuf>,
}

impl Traces {
    fn folder(&mut self, folder: &Path) -> Result<(), String> {
        let missing: Vec<_> = folder.ancestors().take_while(|one| !one.exists()).map(Path::to_path_buf).collect();
        for one in missing.into_iter().rev() {
            fs::create_dir(&one).map_err(|error| format!("{} can't be made: {error}", one.display()))?;
            self.folders.push(one);
        }
        Ok(())
    }

    fn file(&mut self, path: PathBuf, text: &str) -> Result<(), String> {
        if let Some(folder) = path.parent() {
            self.folder(folder)?;
        }
        let failed = |error: std::io::Error| format!("{} can't be written: {error}", path.display());
        let mut file = fs::File::create_new(&path).map_err(failed)?;
        self.files.push(path.clone());
        std::io::Write::write_all(&mut file, text.as_bytes()).map_err(failed)
    }

    /// All that is in `folder`, which had nothing in it when this began. A link counts as a file, nothing behind it is looked at.
    fn all_in(&mut self, folder: &Path) {
        for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
            if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                self.folders.push(entry.path());
                self.all_in(&entry.path());
            } else {
                self.files.push(entry.path());
            }
        }
    }

    fn take_back(self) {
        for file in self.files {
            let _ = fs::remove_file(file);
        }
        // Only an empty one goes, and only one that wasn't there before.
        for folder in self.folders.into_iter().rev() {
            let _ = fs::remove_dir(folder);
        }
    }
}

fn template_of(hidl: &str) -> Option<ProjectTemplate> {
    Some(match hidl {
        "scene_3d" => ProjectTemplate::Scene3d,
        "scene_2d" => ProjectTemplate::Scene2d,
        "desktop_app" => ProjectTemplate::DesktopApp,
        "terminal" => ProjectTemplate::CliScript,
        "library" => ProjectTemplate::Library,
        "super_solstice" => ProjectTemplate::SampleSuperSolstice,
        "rad_horizon_racer" => ProjectTemplate::SampleRadHorizonRacer,
        "solstice_dungeon" => ProjectTemplate::SampleSolsticeDungeon,
        _ => return None,
    })
}

/// Whether a repository of Git is around `folder` already. Then the project belongs to that one.
#[must_use]
pub fn repository_around(folder: &Path) -> Option<PathBuf> {
    folder.ancestors().skip(1).find(|one| one.join(".git").exists()).map(Path::to_path_buf)
}

/// Why a project of the type `one` can't be called `name`.
#[must_use]
pub fn wrong_with(one: Option<&ProjectType>, name: &str) -> Option<String> {
    if name.trim().is_empty() {
        return Some("The project needs a name.".to_owned());
    }
    let Some(wrong) = name.chars().find(|c| c.is_control() || r#"/\:*?"<>|{}"#.contains(*c)) else {
        return one.filter(|one| one.hidl.is_some()).and_then(|_| wrong_name(name.trim()));
    };
    Some(if wrong.is_control() { "There is something in the name that can't be seen.".to_owned() } else { format!("A name can't have {wrong} in it.") })
}

/// What [`make`] says when it was told to stop.
pub const STOPPED: &str = "It was stopped.";

/// Makes the project. If it can't be made whole, or `is_stopped` says so before it is, nothing of it is left behind.
pub fn make(one: &ProjectType, tool: Option<&Tool>, order: &Order, is_stopped: &dyn Fn() -> bool) -> Result<Made, String> {
    let name = order.name.trim();
    if let Some(wrong) = wrong_with(Some(one), name) {
        return Err(wrong);
    }
    if let Some(refusal) = Place::of(&order.folder).refusal() {
        return Err(refusal);
    }
    let names = Names::of(name);
    let version = order.tool_version.as_deref().or(tool.map(|tool| tool.without.as_str())).unwrap_or_default();
    let version = short(version);
    let mut traces = Traces::default();
    let made = traces.folder(&order.folder).and_then(|()| {
        if let Some(hidl) = &one.hidl {
            let template = template_of(hidl).ok_or_else(|| format!("There is no template {hidl}."))?;
            let namespace = if order.namespace.trim().is_empty() { names.pascal() } else { order.namespace.trim().to_owned() };
            scaffold_project(template, &order.folder, name, &namespace, order.typing)?;
            return Ok(());
        }
        for (path, text) in templates(one) {
            traces.file(order.folder.join(names.fill(path, &version)), &names.fill(text, &version))?;
        }
        Ok(())
    });
    let made = made.and_then(|()| if is_stopped() { Err(STOPPED.to_owned()) } else { Ok(()) });
    if let Err(why) = made {
        if one.hidl.is_some() {
            traces.all_in(&order.folder);
        }
        traces.take_back();
        return Err(why);
    }
    let git = order.git && repository_around(&order.folder).is_none();
    let but = git.then(|| GitRepository::init(&order.folder).err()).flatten();
    let opens = (!one.opens.is_empty()).then(|| order.folder.join(names.fill(&one.opens, &version)));
    Ok(Made { folder: order.folder.clone(), opens, but: but.map(|why| format!("Git didn't start in it: {why}")) })
}
