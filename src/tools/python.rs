//! Which Python belongs to a folder, and what its environment has. Everything is read from files, nothing here starts a Python.
//!
//! [`Pythons::for_place`] is the one place that decides. Running, debugging, tests, builds, notebooks and the language server ask
//! it, so they all start the same one.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use crate::settings::workspace_trust_key;
use crate::tools::catalog::locate_on_path;
use crate::tools::lifecycle::{is_trusted, lies_in};

/// The names a Python of the computer may have, the first one before the others. macOS and most Linux distributions come without
/// a `python`, and where there is one it may be Python 2. An active environment comes first in `PATH` and has both.
pub const NAMES_ON_PATH: &[&str] = if cfg!(windows) { &["python", "py", "python3"] } else { &["python3", "python"] };

/// What starts the Python of the computer in a command line, whether it is there or not.
#[must_use]
pub fn program() -> &'static str {
    first_of(crate::testing::runners::on_path)
}

fn first_of(is_there: impl Fn(&str) -> bool) -> &'static str {
    NAMES_ON_PATH.iter().copied().find(|name| is_there(name)).unwrap_or(NAMES_ON_PATH[0])
}

/// How an environment is mostly called. The last one is what conda makes in a folder.
const NAMES: [&str; 4] = [".venv", "venv", "env", ".conda"];
const REQUIREMENTS: &str = "requirements.txt";
/// A folder with one of these is a project of its own, also inside of an open folder.
const PROJECT_FILES: [&str; 6] = ["pyproject.toml", REQUIREMENTS, "setup.py", "setup.cfg", "Pipfile", "manage.py"];

/// Why it is this Python and no other.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    /// Somebody chose it for the folder.
    Chosen,
    /// It belongs to an environment that lies in the folder.
    Environment,
    /// The folder has none, so it is the first one on the `PATH`.
    Machine,
}

/// The Python of a folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Interpreter {
    /// What starts it: the path of the program, or a name on the `PATH` for the one of the machine.
    pub program: String,
    pub source: Source,
}

impl Interpreter {
    /// Where the program lies, `None` when it isn't there.
    #[must_use]
    pub fn path(&self) -> Option<PathBuf> {
        locate_on_path(&self.program)
    }

    /// The environment that it belongs to.
    #[must_use]
    pub fn environment(&self) -> Option<Environment> {
        Environment::around(Path::new(&self.program))
    }

    /// Its version as far as files say it, such as `3.14.2` for an environment and `3.14` for others.
    #[must_use]
    pub fn version(&self) -> Option<String> {
        match self.environment() {
            Some(environment) => environment.version,
            None => version_by_files(&self.path()?),
        }
    }

    /// What a program has to find in its environment so that `python`, `pip` and `pytest` are those of this Python, as after its
    /// `activate`. Nothing for the Python of the machine, which it finds anyway.
    #[must_use]
    pub fn variables(&self) -> Vec<(String, Option<String>)> {
        if self.source == Source::Machine {
            return Vec::new();
        }
        let mut folders: Vec<PathBuf> = Path::new(&self.program).parent().map(Path::to_path_buf).into_iter().collect();
        let mut variables = Vec::new();
        if let Some(environment) = self.environment() {
            // Conda has its programs beside Python and not where Python is.
            folders.extend(Some(environment.folder.join("Scripts")).filter(|scripts| cfg!(windows) && !folders.contains(scripts)));
            variables.push(("VIRTUAL_ENV".to_owned(), Some(environment.folder.to_string_lossy().into_owned())));
            variables.push(("PYTHONHOME".to_owned(), None));
        }
        let path = std::env::var_os("PATH").unwrap_or_default();
        if let Ok(path) = std::env::join_paths(folders.into_iter().chain(std::env::split_paths(&path))) {
            variables.push(("PATH".to_owned(), Some(path.to_string_lossy().into_owned())));
        }
        variables
    }

    /// `Python 3.14.2 (.venv)`, with what tells it from the others in brackets.
    #[must_use]
    pub fn label(&self) -> String {
        let name = self.version().map_or_else(|| "Python".to_owned(), |version| format!("Python {version}"));
        let environment = self.environment().and_then(|environment| Some(environment.folder.file_name()?.to_string_lossy().into_owned()));
        environment.map_or(name.clone(), |environment| format!("{name} ({environment})"))
    }
}

/// `3.14` of a Python that is no environment: from the library beside it on Windows, and from the name that it has in the end
/// elsewhere, as `python3` leads to `python3.14`.
fn version_by_files(python: &Path) -> Option<String> {
    let of_name = |name: &str| {
        let digits = name.strip_prefix("python3")?;
        let digits = digits.strip_prefix('.').unwrap_or(digits);
        let end = digits.find(|c: char| !c.is_ascii_digit()).unwrap_or(digits.len());
        (end > 0).then(|| format!("3.{}", &digits[..end]))
    };
    if cfg!(windows) {
        let beside = fs::read_dir(python.parent()?).ok()?.flatten();
        return beside.filter_map(|entry| entry.file_name().into_string().ok()).find_map(|name| of_name(name.to_ascii_lowercase().strip_suffix(".dll")?));
    }
    of_name(&fs::canonicalize(python).ok()?.file_name()?.to_string_lossy())
}

/// Which Python runs what. It is a copy of what the window knows, so it can go along to other threads.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Pythons {
    /// What somebody chose, by the folders as [`workspace_trust_key`] writes them.
    pub chosen: BTreeMap<String, String>,
    /// The open folders.
    pub roots: Vec<PathBuf>,
    /// The folders that are trusted, written the same way.
    pub trusted: BTreeSet<String>,
}

impl Pythons {
    /// The Python for a file or a folder. The nearest folder around it decides, up to the open folder: first with what was chosen
    /// for it, then with its environment. Without either it is the Python of the machine.
    ///
    /// One that lies in a folder nobody trusts is never the answer, as it came with that folder.
    #[must_use]
    pub fn for_place(&self, place: &Path) -> Interpreter {
        for folder in self.around(place) {
            let chosen = self.chosen.get(&workspace_trust_key(folder)).filter(|python| self.may_start(Path::new(python)));
            if let Some(program) = chosen {
                return Interpreter { program: program.clone(), source: Source::Chosen };
            }
            if let Some(environment) = Environment::of(folder).filter(|_| is_trusted(&self.trusted, folder)) {
                return Interpreter { program: environment.python.to_string_lossy().into_owned(), source: Source::Environment };
            }
        }
        Self::of_machine()
    }

    /// The Python that runs where no folder has a say.
    #[must_use]
    pub fn of_machine() -> Interpreter {
        Interpreter { program: program().to_owned(), source: Source::Machine }
    }

    /// The folder that a choice for `place` is kept for: the nearest one around it that is a project, or else the open folder.
    #[must_use]
    pub fn folder_of(&self, place: &Path) -> PathBuf {
        let around = self.around(place);
        let is_project = |folder: &&Path| PROJECT_FILES.iter().any(|name| folder.join(name).is_file()) || Environment::of(folder).is_some();
        let found = around.iter().copied().find(is_project).or_else(|| around.last().copied());
        found.unwrap_or(place).to_path_buf()
    }

    /// The folders that have a say, the nearest one first. For a file that lies in no open folder that is only its own.
    fn around<'a>(&self, place: &'a Path) -> Vec<&'a Path> {
        let start = if place.is_dir() { place } else { place.parent().unwrap_or(place) };
        let open: Vec<&Path> = start.ancestors().filter(|folder| self.roots.iter().any(|root| lies_in(folder, root))).collect();
        if open.is_empty() { vec![start] } else { open }
    }

    /// Whether `python` is there and didn't come with a folder that nobody trusts.
    fn may_start(&self, python: &Path) -> bool {
        let is_foreign = self.roots.iter().any(|root| lies_in(python, root)) && !is_trusted(&self.trusted, python);
        python.is_file() && !is_foreign
    }

    /// What can be chosen for `place`: the environments around it and in the open folders, then every Python of the machine.
    /// Reads many folders, so it is meant for a thread of its own.
    #[must_use]
    pub fn found_for(&self, place: &Path) -> Vec<Interpreter> {
        let mut found: Vec<Interpreter> = Vec::new();
        let mut seen = HashSet::new();
        let below = self.roots.iter().flat_map(|root| folders_in(root));
        let folders: Vec<PathBuf> = self.around(place).into_iter().map(Path::to_path_buf).chain(self.roots.iter().cloned()).chain(below).collect();
        for folder in folders.iter().filter(|folder| is_trusted(&self.trusted, folder)) {
            if let Some(environment) = Environment::of(folder)
                && seen.insert(workspace_trust_key(&environment.python))
            {
                found.push(Interpreter { program: environment.python.to_string_lossy().into_owned(), source: Source::Environment });
            }
        }
        for python in of_this_machine() {
            // `python3` and `python3.14` are often links to the same one, and an environment is a link to the one it was made from.
            let real = if Environment::around(&python).is_some() { python.clone() } else { fs::canonicalize(&python).unwrap_or_else(|_| python.clone()) };
            if self.may_start(&python) && seen.insert(workspace_trust_key(&real)) {
                found.push(Interpreter { program: python.to_string_lossy().into_owned(), source: Source::Machine });
            }
        }
        found
    }
}

fn folders_in(folder: &Path) -> Vec<PathBuf> {
    let entries = fs::read_dir(folder).into_iter().flatten().flatten();
    let mut folders: Vec<PathBuf> = entries.map(|entry| entry.path()).filter(|path| path.is_dir()).collect();
    folders.sort();
    folders
}

/// Every Python that is installed where installers put them: on the `PATH`, and in the folders of python.org, Homebrew, pyenv, uv
/// and conda.
fn of_this_machine() -> Vec<PathBuf> {
    let mut found = Vec::new();
    let is_python = |name: &str| {
        let name = name.strip_suffix(".exe").unwrap_or(name);
        name.strip_prefix("python").is_some_and(|rest| rest.is_empty() || rest.starts_with('3') && rest.chars().all(|c| c.is_ascii_digit() || c == '.'))
    };
    let path = std::env::var_os("PATH").unwrap_or_default();
    let mut bins: Vec<PathBuf> = std::env::split_paths(&path).collect();
    if cfg!(not(windows)) {
        bins.extend(["/usr/bin", "/usr/local/bin", "/opt/homebrew/bin"].map(PathBuf::from));
    }
    for bin in bins {
        let mut names: Vec<String> = fs::read_dir(&bin).into_iter().flatten().flatten().filter_map(|entry| entry.file_name().into_string().ok()).filter(|name| is_python(name)).collect();
        names.sort();
        // Windows has a `python.exe` that is no program and only opens the Microsoft Store. One from there has its version in its name.
        let is_real = |python: &PathBuf| fs::metadata(python).is_ok_and(|about| about.is_file() && about.len() > 0) || python.to_string_lossy().contains("python3.");
        found.extend(names.iter().map(|name| bin.join(name)).filter(is_real));
    }
    let variable = |name: &str| std::env::var_os(name).map(PathBuf::from);
    let home = std::env::home_dir();
    let below_home = |rest: &str| home.as_ref().map(|home| home.join(rest));
    let mut installs: Vec<PathBuf> = Vec::new();
    if cfg!(windows) {
        installs.extend(variable("LOCALAPPDATA").map(|folder| folder.join("Programs/Python")));
        installs.extend(variable("ProgramFiles"));
        installs.extend(variable("APPDATA").map(|folder| folder.join("uv/python")));
        installs.extend(below_home(".pyenv/pyenv-win/versions"));
    } else {
        installs.extend(below_home(".pyenv/versions"));
        installs.extend(below_home(".local/share/uv/python"));
    }
    found.extend(installs.iter().flat_map(|folder| folders_in(folder)).filter_map(|folder| python_in(&folder)));
    let environments = below_home(".conda/environments.txt").and_then(|list| fs::read_to_string(list).ok()).unwrap_or_default();
    found.extend(environments.lines().filter_map(|folder| python_in(Path::new(folder.trim()))));
    found
}

/// The program of an installation, which stands at its top on Windows.
fn python_in(folder: &Path) -> Option<PathBuf> {
    let python = folder.join(if cfg!(windows) { "python.exe" } else { "bin/python3" });
    python.is_file().then_some(python)
}

/// An environment made with `python -m venv` or by a tool that does the same, or by conda.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Environment {
    pub folder: PathBuf,
    pub python: PathBuf,
    /// The version of the Python that it was made from.
    pub version: Option<String>,
}

impl Environment {
    /// The one that lies in `folder`.
    #[must_use]
    pub fn of(folder: &Path) -> Option<Self> {
        NAMES.iter().find_map(|name| Self::at(folder.join(name)))
    }

    /// The one that `folder` is.
    fn at(folder: PathBuf) -> Option<Self> {
        let (python, version) = if let Ok(config) = fs::read_to_string(folder.join("pyvenv.cfg")) {
            // `version` in those of Python itself, `version_info` in those of virtualenv and uv.
            let version = config.lines().filter_map(|line| line.split_once('=')).find(|(key, _)| key.trim().starts_with("version"));
            let version = version.map(|(_, version)| version.trim().split('.').take(3).collect::<Vec<_>>().join("."));
            (folder.join(if cfg!(windows) { "Scripts/python.exe" } else { "bin/python" }), version)
        } else {
            // Conda writes a file for each package, and Python is one of them: `python-3.14.2-h2628c8c_0.json`.
            let packages = fs::read_dir(folder.join("conda-meta")).ok()?.flatten().filter_map(|entry| entry.file_name().into_string().ok());
            let version = packages.filter_map(|name| Some(name.strip_prefix("python-")?.split_once('-')?.0.to_owned())).find(|version| version.starts_with(|c: char| c.is_ascii_digit()));
            (folder.join(if cfg!(windows) { "python.exe" } else { "bin/python" }), version)
        };
        python.is_file().then_some(Self { folder, python, version })
    }

    /// The one that a Python belongs to, by the path of its program.
    #[must_use]
    pub fn around(python: &Path) -> Option<Self> {
        python.ancestors().skip(1).take(2).filter(|folder| !folder.as_os_str().is_empty()).find_map(|folder| Self::at(folder.to_path_buf()))
    }

    /// The packages that are in it, by the names that [`plain`] gives them.
    fn packages(&self) -> HashSet<String> {
        let places = if cfg!(windows) {
            vec![self.folder.join("Lib/site-packages")]
        } else {
            let versions = fs::read_dir(self.folder.join("lib")).into_iter().flatten().flatten();
            versions.map(|version| version.path().join("site-packages")).collect()
        };
        let entries = places.iter().filter_map(|place| fs::read_dir(place).ok()).flatten().flatten();
        let named = entries.filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            let name = name.strip_suffix(".dist-info").or_else(|| name.strip_suffix(".egg-info"))?;
            Some(plain(name.split_once('-').map_or(name, |(name, _)| name)))
        });
        named.collect()
    }

    /// Whether it has a package, by the name that `pip` installs it with.
    #[must_use]
    pub fn has(&self, package: &str) -> bool {
        self.packages().contains(&plain(package))
    }
}

/// What a project says that it needs.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Packages {
    pub count: usize,
    /// Those that the environment doesn't have. Without one nobody knows.
    pub missing: Vec<String>,
}

impl Packages {
    /// Those of the `requirements.txt` in `folder`.
    #[must_use]
    pub fn of(folder: &Path, environment: Option<&Environment>) -> Option<Self> {
        let text = fs::read_to_string(folder.join(REQUIREMENTS)).ok()?;
        let there = environment.map(Environment::packages);
        let mut packages = Self::default();
        for (name, only_sometimes) in text.lines().filter_map(needed) {
            packages.count += 1;
            if there.as_ref().is_some_and(|there| !there.contains(&plain(name))) && !only_sometimes {
                packages.missing.push(name.to_owned());
            }
        }
        Some(packages)
    }
}

/// The package that a line of a `requirements.txt` names, and whether it is only for some systems or versions of Python. Lines
/// with an option, an address or a path name none.
fn needed(line: &str) -> Option<(&str, bool)> {
    let line = line.split(" #").next().unwrap_or_default().trim();
    if line.is_empty() || line.starts_with(['#', '-', '.', '/']) {
        return None;
    }
    let (package, when) = line.split_once(';').unwrap_or((line, ""));
    let end = package.find(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))).unwrap_or(package.len());
    let (name, rest) = package.split_at(end);
    (!name.is_empty() && !rest.starts_with([':', '/', '\\'])).then_some((name, !when.trim().is_empty()))
}

/// `Foo.Bar_baz` and `foo-bar-baz` are the same package.
fn plain(name: &str) -> String {
    let words = name.split(['-', '_', '.']).filter(|word| !word.is_empty());
    words.map(str::to_ascii_lowercase).collect::<Vec<_>>().join("-")
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn python3_comes_before_python_where_a_system_has_both() {
        let of = |there: &'static [&'static str]| first_of(|name| there.contains(&name));
        assert_eq!(of(&["python", "python3"]), if cfg!(windows) { "python" } else { "python3" });
        assert_eq!(of(&["python"]), "python");
        assert_eq!(of(&["python3"]), "python3");
        assert_eq!(of(&[]), if cfg!(windows) { "python" } else { "python3" });
    }

    /// Writes what an environment has on the disk, with a file in place of its Python.
    pub(crate) fn make(folder: &Path, packages: &[&str]) {
        let environment = folder.join(".venv");
        let (python, site) = if cfg!(windows) { ("Scripts/python.exe", "Lib/site-packages") } else { ("bin/python", "lib/python3.15/site-packages") };
        fs::create_dir_all(environment.join(python).parent().expect("a folder")).expect("the folder of its Python");
        fs::write(environment.join(python), "").expect("its Python");
        fs::write(environment.join("pyvenv.cfg"), "home = C:\\Python315\nversion = 3.15.2\n").expect("its file");
        for package in packages {
            fs::create_dir_all(environment.join(site).join(format!("{package}.dist-info"))).expect("a package");
        }
    }

    fn pythons(root: &Path, trusted: &[&Path]) -> Pythons {
        Pythons { chosen: BTreeMap::new(), roots: vec![root.to_path_buf()], trusted: trusted.iter().map(|folder| workspace_trust_key(folder)).collect() }
    }

    #[test]
    fn a_file_has_the_environment_of_the_nearest_folder_around_it() {
        let folder = tempfile::tempdir().expect("a folder");
        let root = folder.path();
        make(root, &[]);
        fs::create_dir_all(root.join("service/src")).expect("a folder in it");
        let file = root.join("service/src/main.py");
        let all = pythons(root, &[root]);
        let found = all.for_place(&file);
        assert_eq!((found.source, found.version().as_deref()), (Source::Environment, Some("3.15.2")));
        assert_eq!(found.environment().expect("one").folder, root.join(".venv"));
        assert_eq!(found.label(), "Python 3.15.2 (.venv)");
        make(&root.join("service"), &[]);
        assert_eq!(all.for_place(&file).environment().expect("its own").folder, root.join("service/.venv"));
        assert_eq!(all.for_place(root).environment().expect("the outer one").folder, root.join(".venv"));
        // One that lies around the open folder isn't of it.
        let other = pythons(&root.join("other"), &[root]);
        assert_eq!(other.for_place(&root.join("other/main.py")), Pythons::of_machine());
        fs::remove_file(&found.program).expect("without its Python");
        assert_eq!(all.for_place(root), Pythons::of_machine());
    }

    #[test]
    fn what_was_chosen_for_a_folder_comes_before_its_environment() {
        let folder = tempfile::tempdir().expect("a folder");
        let root = &folder.path().join("project");
        make(root, &[]);
        make(&root.join("tools"), &[]);
        let own = folder.path().join("own-python.exe");
        fs::write(&own, "").expect("another Python");
        let mut all = pythons(root, &[root]);
        assert_eq!(all.folder_of(&root.join("src/main.py")), *root);
        assert_eq!(all.folder_of(&root.join("tools/main.py")), root.join("tools"));
        all.chosen.insert(workspace_trust_key(root), own.to_string_lossy().into_owned());
        let found = all.for_place(&root.join("src/main.py"));
        assert_eq!((found.source, Path::new(&found.program)), (Source::Chosen, own.as_path()));
        // A project inside of it has its own environment, which is nearer.
        assert_eq!(all.for_place(&root.join("tools/main.py")).source, Source::Environment);
        // One that is gone isn't started.
        fs::remove_file(&own).expect("gone");
        assert_eq!(all.for_place(root).source, Source::Environment);
    }

    #[test]
    fn nothing_that_came_with_a_folder_is_started_before_it_is_trusted() {
        let folder = tempfile::tempdir().expect("a folder");
        let root = folder.path();
        make(root, &[]);
        let own = Environment::of(root).expect("its environment").python.to_string_lossy().into_owned();
        let mut all = pythons(root, &[]);
        assert_eq!(all.for_place(root), Pythons::of_machine());
        assert!(all.found_for(root).iter().all(|python| python.program != own));
        all.chosen.insert(workspace_trust_key(root), own.clone());
        assert_eq!(all.for_place(root), Pythons::of_machine(), "also when it was chosen while the folder was trusted");
        all.trusted.insert(workspace_trust_key(root));
        assert_eq!(all.for_place(root), Interpreter { program: own.clone(), source: Source::Chosen });
        assert_eq!(all.found_for(root).first().map(|python| python.program.clone()), Some(own));
    }

    #[test]
    fn an_environment_of_conda_says_its_version() {
        let folder = tempfile::tempdir().expect("a folder");
        let conda = folder.path().join(".conda");
        let python = conda.join(if cfg!(windows) { "python.exe" } else { "bin/python" });
        fs::create_dir_all(python.parent().expect("a folder")).expect("its folder");
        fs::create_dir_all(conda.join("conda-meta")).expect("its packages");
        fs::write(&python, "").expect("its Python");
        for name in ["python-dateutil-2.9.0-py_0.json", "python-3.14.2-h2628c8c_0.json"] {
            fs::write(conda.join("conda-meta").join(name), "{}").expect("a package");
        }
        let found = Environment::of(folder.path()).expect("one");
        assert_eq!((found.python.clone(), found.version.as_deref()), (python.clone(), Some("3.14.2")));
        assert_eq!(Environment::around(&python), Some(found));
    }

    #[test]
    fn the_packages_that_are_missing_have_their_names() {
        let folder = tempfile::tempdir().expect("a folder");
        let root = folder.path();
        assert_eq!(Packages::of(root, None), None);
        make(root, &["Flask-3.1.2", "ruamel_yaml-0.18.6"]);
        let text = "# what it needs\nflask[async]>=3  # the pages\nruamel.yaml\nnumpy==2.4\npywin32; sys_platform == 'win32'\n-r more.txt\n./own\nhttps://example.com/a.whl\n";
        fs::write(root.join(REQUIREMENTS), text).expect("the list");
        let environment = Environment::of(root).expect("one");
        let packages = Packages::of(root, Some(&environment)).expect("a list");
        assert_eq!((packages.count, packages.missing), (4, vec!["numpy".to_owned()]));
        assert!(environment.has("Flask") && !environment.has("debugpy"));
        assert_eq!(Packages::of(root, None).expect("a list").missing, Vec::<String>::new(), "nobody knows");
    }
}
