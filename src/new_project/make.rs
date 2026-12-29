//! Makes a project from the [table](super::table), without any window.

use std::fs;
use std::path::{Component, Path, PathBuf};

use include_dir::{Dir, include_dir};

use super::names::{Names, wrong_name, wrong_word};
use super::table::{ProjectType, Tool};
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
    /// What the files and the code call it. Without one it is made from the name.
    pub word: String,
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
    /// The commands that load what it needs, to be run in its folder.
    pub loads: Vec<String>,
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
                Some(drive) if !drive.exists() => Self::Unreadable(format!("{} doesn't exist", drive.display())),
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
            Self::Taken(1, _) => "Folder not empty. Existing files are never overwritten.".to_owned(),
            Self::Taken(count, more) => {
                let more = if *more { "more than " } else { "" };
                format!("Folder contains {more}{count} files. Existing files are never overwritten.")
            }
            Self::AFile => "A file with this name exists".to_owned(),
            Self::NotWhole => "Enter an absolute path, such as D:\\Code\\my_project".to_owned(),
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

/// `10.0` of `10.0.402`, which is what a project is written for.
fn short(version: &str) -> String {
    version.split('.').take(2).collect::<Vec<_>>().join(".")
}

/// The paths of what a type is written from, as they will be called.
#[must_use]
pub fn files_of(one: &ProjectType, name: &str, word: &str) -> Vec<String> {
    let names = Names::of(name, word);
    let mut paths: Vec<_> = templates(one).into_iter().map(|(path, _)| names.fill(path, "")).collect();
    paths.sort();
    paths
}

/// The commands that load what a type needs, as they will be run.
#[must_use]
pub fn loads_of(one: &ProjectType, name: &str, word: &str) -> Vec<String> {
    let names = Names::of(name, word);
    one.download.iter().flat_map(|download| &download.commands).map(|command| names.fill(command, "")).collect()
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
            fs::create_dir(&one).map_err(|error| format!("Can't create {}: {error}", one.display()))?;
            self.folders.push(one);
        }
        Ok(())
    }

    fn file(&mut self, path: PathBuf, text: &str) -> Result<(), String> {
        if let Some(folder) = path.parent() {
            self.folder(folder)?;
        }
        let failed = |error: std::io::Error| format!("Can't write {}: {error}", path.display());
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
        "forest" => ProjectTemplate::SampleForest,
        "bistro" => ProjectTemplate::SampleBistro,
        _ => return None,
    })
}

/// Whether a repository of Git is around `folder` already. Then the project belongs to that one.
#[must_use]
pub fn repository_around(folder: &Path) -> Option<PathBuf> {
    folder.ancestors().skip(1).find(|one| one.join(".git").exists()).map(Path::to_path_buf)
}

/// What [`make`] says when it was told to stop.
pub const STOPPED: &str = "Canceled";

/// Makes the project. If it can't be made whole, or `is_stopped` says so before it is, nothing of it is left behind.
pub fn make(one: &ProjectType, tool: Option<&Tool>, order: &Order, is_stopped: &dyn Fn() -> bool) -> Result<Made, String> {
    let name = order.name.trim();
    let word = order.word.trim();
    if let Some(wrong) = wrong_name(name).or_else(|| wrong_word(word).filter(|_| !word.is_empty())) {
        return Err(wrong);
    }
    if let Some(refusal) = Place::of(&order.folder).refusal() {
        return Err(refusal);
    }
    let names = Names::of(name, word);
    let version = order.tool_version.as_deref().or(tool.map(|tool| tool.without.as_str())).unwrap_or_default();
    let version = short(version);
    let mut traces = Traces::default();
    let made = traces.folder(&order.folder).and_then(|()| {
        if let Some(hidl) = &one.hidl {
            let template = template_of(hidl).ok_or_else(|| format!("Template {hidl} not found"))?;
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
    Ok(Made { folder: order.folder.clone(), opens, loads: loads_of(one, name, word), but: but.map(|why| format!("git init failed: {why}")) })
}
