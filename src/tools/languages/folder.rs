//! What the folder that is open says about its languages: which there are, and whether what they need of the folder is there. It
//! only reads names and a few small files.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use super::{Part, State};
use crate::tools::catalog::ServerCatalog;
use crate::tools::python::{self, Environment, Packages};
use crate::tools::setup_flow::{Does, Step};
use crate::words::counted;

/// Folders with what others wrote or a build made.
const NOT_OURS: [&str; 13] =
    ["target", "node_modules", "bin", "obj", "build", "dist", "out", "vendor", "venv", "env", "__pycache__", "packages", "third_party"];
/// How deep, how many files and how long the languages of a folder are looked for. The first ones say enough.
const DEEP: usize = 6;
const MANY: usize = 20_000;
const LONG: Duration = Duration::from_secs(2);
/// How deep a project may lie in the folder.
const PROJECT_DEEP: usize = 2;

/// What was read.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Folder {
    pub path: Option<PathBuf>,
    pub is_trusted: bool,
    /// How many files have an ending, in small letters and with its point.
    pub endings: HashMap<String, usize>,
    /// By the names of the servers.
    pub facts: HashMap<String, Vec<Fact>>,
    pub python: Option<Environment>,
}

/// Something that the folder has or needs.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Fact {
    pub label: &'static str,
    pub says: String,
    pub more: String,
    pub needs: Option<Need>,
}

/// What puts it there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Need {
    /// `Making the environment`, as long as it is at work, and the button that begins it.
    pub at_work: &'static str,
    pub button: &'static str,
    pub good_for: String,
    pub command: String,
    pub folder: PathBuf,
    /// Everything works without it.
    pub is_optional: bool,
    /// The command starts what is written in the folder.
    pub runs_its_code: bool,
}

impl Folder {
    /// Reads `path`. Meant for a thread of its own.
    #[must_use]
    pub fn read(path: &Path, is_trusted: bool, catalog: &ServerCatalog) -> Self {
        let mut endings = HashMap::new();
        count(path, DEEP, &mut MANY.clone(), Instant::now() + LONG, &mut endings);
        let python = Environment::of(path);
        let has = |extensions: &[String]| extensions.iter().any(|ending| endings.contains_key(&ending.to_ascii_lowercase()));
        let of_these = catalog.servers().iter().filter(|spec| has(&spec.extensions));
        let facts = of_these.map(|spec| (spec.name.clone(), facts_of(&spec.name, path, python.as_ref())));
        let facts = facts.filter(|(_, facts)| !facts.is_empty()).collect();
        Self { path: Some(path.to_path_buf()), is_trusted, facts, python, endings }
    }

    /// The environment that programs may be started from.
    #[must_use]
    pub fn usable_python(&self) -> Option<&Environment> {
        self.python.as_ref().filter(|_| self.is_trusted)
    }
}

impl Fact {
    fn new(label: &'static str, says: impl Into<String>, more: impl Into<String>) -> Self {
        Self { label, says: says.into(), more: more.into(), needs: None }
    }

    /// Fills the row for it.
    pub(super) fn part(&self, mut part: Part, folder: &Folder) -> Part {
        part.name.clone_from(&self.says);
        part.state = State::Here { place: self.more.clone() };
        if let Some(need) = &self.needs {
            part.good_for.clone_from(&need.good_for);
            if need.runs_its_code && !folder.is_trusted {
                part.state = State::WaitsForTrust;
                part.good_for.push_str(" That can run code of the folder.");
            } else {
                part.state = if need.is_optional { State::CouldBeHere } else { State::Missing };
                let does = Does::Run { command: need.command.clone(), folder: Some(need.folder.clone()) };
                part.steps = vec![Step { name: String::new(), at_work: need.at_work.to_owned(), does }];
                part.button = need.button;
            }
        }
        part
    }
}

fn count(folder: &Path, deep: usize, left: &mut usize, until: Instant, endings: &mut HashMap<String, usize>) {
    let mut inner = Vec::new();
    for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
        if *left == 0 || Instant::now() > until {
            return;
        }
        let Ok(kind) = entry.file_type() else { continue };
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if kind.is_file() {
            *left -= 1;
            if let Some(at) = name.rfind('.') {
                *endings.entry(name[at..].to_ascii_lowercase()).or_default() += 1;
            }
        } else if kind.is_dir() && deep > 0 && !name.starts_with('.') && !NOT_OURS.contains(&&*name.to_ascii_lowercase()) {
            inner.push(entry.path());
        }
    }
    for folder in inner {
        count(&folder, deep - 1, left, until, endings);
    }
}

/// The file whose name `is_it` likes that lies least deep in `folder`.
fn find(folder: &Path, deep: usize, is_it: &dyn Fn(&str) -> bool) -> Option<PathBuf> {
    let mut level = vec![folder.to_path_buf()];
    for _ in 0..=deep {
        let mut below = Vec::new();
        for folder in level {
            let mut files = Vec::new();
            for entry in fs::read_dir(&folder).into_iter().flatten().flatten() {
                let Ok(kind) = entry.file_type() else { continue };
                let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
                if kind.is_file() && is_it(&name) {
                    files.push(entry.path());
                } else if kind.is_dir() && !name.starts_with('.') && !NOT_OURS.contains(&&*name) {
                    below.push(entry.path());
                }
            }
            if let Some(first) = files.into_iter().min() {
                return Some(first);
            }
        }
        below.sort();
        level = below;
    }
    None
}

/// How the folder says where a file of it is.
fn inside(root: &Path, file: &Path) -> String {
    file.strip_prefix(root).unwrap_or(file).to_string_lossy().into_owned()
}

/// What there is to say for the files of one server.
fn facts_of(server: &str, root: &Path, python: Option<&Environment>) -> Vec<Fact> {
    let file = |names: &'static [&'static str]| find(root, PROJECT_DEEP, &move |name| names.contains(&name));
    let project = |label, names| file(names).map(|path| Fact::new(label, inside(root, &path), "")).into_iter().collect::<Vec<_>>();
    match server {
        "python" => of_python(root, python),
        "csharp" => of_dotnet(root),
        "typescript" | "svelte" => {
            let mut facts = project("Project", &["tsconfig.json", "jsconfig.json"]);
            facts.extend(of_node(root));
            facts
        }
        "cpp" => of_cmake(root).into_iter().collect(),
        "rust" => project("Project", &["cargo.toml"]),
        "go" => project("Module", &["go.work", "go.mod"]),
        "d" => project("Project", &["dub.json", "dub.sdl"]),
        _ => Vec::new(),
    }
}

fn of_python(root: &Path, python: Option<&Environment>) -> Vec<Fact> {
    let packages = Packages::of(root, python);
    let mut facts = Vec::new();
    if let Some(environment) = python {
        let from = environment.version.as_ref().map(|version| format!("made from Python {version}")).unwrap_or_default();
        facts.push(Fact::new("Environment", inside(root, &environment.folder), from));
    } else if packages.is_some() || root.join("pyproject.toml").is_file() {
        let need = Need {
            at_work: "Making the environment",
            button: "Make One",
            good_for: "In an environment of its own the packages of this project don't get in the way of those of others. Without one they go \
                       into the Python of this computer."
                .to_owned(),
            command: format!("{} -m venv .venv", python::program()),
            folder: root.to_path_buf(),
            is_optional: true,
            runs_its_code: false,
        };
        facts.push(Fact { needs: Some(need), ..Fact::new("Environment", "none", "") });
    }
    if let Some(packages) = packages {
        let all = counted(packages.count, "package");
        let more = if python.is_some() { format!("{all}, all there") } else { all };
        let mut fact = Fact::new("Packages", "requirements.txt", more);
        if let Some(environment) = python.filter(|_| !packages.missing.is_empty()) {
            const NAMED: usize = 3;
            let missing = &packages.missing;
            let mut names = missing.iter().take(NAMED).map(String::as_str).collect::<Vec<_>>().join(", ");
            if missing.len() > NAMED {
                names.push_str(&format!(" and {} more", missing.len() - NAMED));
            }
            fact.says = format!("{} of {} missing", missing.len(), packages.count);
            fact.needs = Some(Need {
                at_work: "Getting the packages",
                button: "Get Them",
                good_for: format!("requirements.txt names {names}, and the environment doesn't have {}.", if missing.len() == 1 { "it" } else { "them" }),
                command: format!("{} -m pip install -r requirements.txt", quoted(&inside(root, &environment.python))),
                folder: root.to_path_buf(),
                is_optional: false,
                runs_its_code: true,
            });
        }
        facts.push(fact);
    }
    facts
}

fn quoted(path: &str) -> String {
    if path.contains(' ') { format!("\"{path}\"") } else { path.to_owned() }
}

fn of_dotnet(root: &Path) -> Vec<Fact> {
    let ends = |endings: &'static [&'static str]| find(root, PROJECT_DEEP, &move |name| endings.iter().any(|ending| name.ends_with(ending)));
    let project = ends(&[".csproj", ".fsproj"]);
    let Some(first) = ends(&[".sln", ".slnx"]).or_else(|| project.clone()) else {
        // Its server reads nothing outside of a project.
        return vec![Fact::new("Project", "none", "csharp-ls checks only files of a project or a solution")];
    };
    let mut facts = vec![Fact::new("Project", inside(root, &first), "")];
    if let Some(folder) = project.as_deref().and_then(Path::parent) {
        let is_there = folder.join("obj/project.assets.json").is_file();
        facts.push(if is_there {
            Fact::new("Packages", "all there", "")
        } else {
            let need = Need {
                at_work: "Getting the packages",
                button: "Get Them",
                good_for: "The project names packages that aren't on this computer yet, so what comes from them is unknown.".to_owned(),
                command: "dotnet restore".to_owned(),
                folder: folder.to_path_buf(),
                is_optional: false,
                runs_its_code: true,
            };
            Fact { needs: Some(need), ..Fact::new("Packages", "missing", "") }
        });
    }
    facts
}

fn of_node(root: &Path) -> Option<Fact> {
    let package = find(root, PROJECT_DEEP, &|name| name == "package.json")?;
    let folder = package.parent()?;
    let text = fs::read_to_string(&package).ok()?;
    let read: serde_json::Value = serde_json::from_str(&text).ok()?;
    let named = ["dependencies", "devDependencies"].iter().filter_map(|key| read.get(key)?.as_object());
    let count: usize = named.map(serde_json::Map::len).sum();
    if count == 0 {
        return None;
    }
    let all = counted(count, "package");
    // A workspace keeps them at its top.
    let is_there = folder.ancestors().take_while(|folder| folder.starts_with(root)).any(|folder| folder.join("node_modules").is_dir());
    if is_there {
        return Some(Fact::new("Packages", inside(root, &package), all));
    }
    let managers = [("pnpm-lock.yaml", "pnpm install"), ("yarn.lock", "yarn install"), ("bun.lock", "bun install"), ("bun.lockb", "bun install")];
    let command = managers.iter().find(|(lock, _)| folder.join(lock).is_file()).map_or("npm install", |(_, command)| command);
    let need = Need {
        at_work: "Getting the packages",
        button: "Get Them",
        good_for: format!("{} names {all}, and they aren't in the folder yet.", inside(root, &package)),
        command: command.to_owned(),
        folder: folder.to_path_buf(),
        is_optional: false,
        runs_its_code: true,
    };
    Some(Fact { needs: Some(need), ..Fact::new("Packages", "missing", "") })
}

fn of_cmake(root: &Path) -> Option<Fact> {
    const COMMANDS: &str = "compile_commands.json";
    let found = [root.join(COMMANDS), root.join("build").join(COMMANDS)].into_iter().find(|path| path.is_file());
    if let Some(found) = found {
        return Some(Fact::new("Compiler flags", inside(root, &found), ""));
    }
    root.join("CMakeLists.txt").is_file().then(|| {
        let need = Need {
            at_work: "Writing the compiler flags",
            button: "Write Them",
            good_for: format!("CMake can write {COMMANDS}, and from that clangd knows where the headers of the project are."),
            command: "cmake -B build -DCMAKE_EXPORT_COMPILE_COMMANDS=ON".to_owned(),
            folder: root.to_path_buf(),
            is_optional: false,
            runs_its_code: true,
        };
        Fact { needs: Some(need), ..Fact::new("Compiler flags", "missing", "") }
    })
}
