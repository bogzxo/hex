//! The Python that a project brings with it, read from its folder. Nothing here starts one.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

/// The names a Python of the computer may have, the first one before the others. macOS and most Linux distributions come without
/// a `python`, and where there is one it may be Python 2. An active environment comes first in `PATH` and has both.
pub const NAMES_ON_PATH: &[&str] = if cfg!(windows) { &["python", "py", "python3"] } else { &["python3", "python"] };

/// What starts the Python of the computer in a command line, whether it is there or not.
#[must_use]
pub fn program() -> &'static str {
    if cfg!(windows) { NAMES_ON_PATH[0] } else { first_of(crate::testing::runners::on_path) }
}

fn first_of(is_there: impl Fn(&str) -> bool) -> &'static str {
    NAMES_ON_PATH.iter().copied().find(|name| is_there(name)).unwrap_or(NAMES_ON_PATH[0])
}

/// How an environment is mostly called.
const NAMES: [&str; 3] = [".venv", "venv", "env"];
const REQUIREMENTS: &str = "requirements.txt";

/// An environment made with `python -m venv` or by a tool that does the same.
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
        NAMES.iter().find_map(|name| {
            let folder = folder.join(name);
            let config = fs::read_to_string(folder.join("pyvenv.cfg")).ok()?;
            let python = folder.join(if cfg!(windows) { "Scripts/python.exe" } else { "bin/python" });
            // `version` in those of Python itself, `version_info` in those of virtualenv and uv.
            let version = config.lines().filter_map(|line| line.split_once('=')).find(|(key, _)| key.trim().starts_with("version"));
            let version = version.map(|(_, version)| version.trim().split('.').take(3).collect::<Vec<_>>().join("."));
            python.is_file().then_some(Self { folder, python, version })
        })
    }

    /// The one for a file: beside it or in a folder around it, up to `root`.
    #[must_use]
    pub fn for_file(file: &Path, root: &Path) -> Option<Self> {
        file.ancestors().skip(1).take_while(|folder| folder.starts_with(root)).find_map(Self::of)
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

    #[test]
    fn a_file_has_the_environment_of_the_nearest_folder_around_it() {
        let folder = tempfile::tempdir().expect("a folder");
        let root = folder.path();
        make(root, &[]);
        fs::create_dir_all(root.join("service/src")).expect("a folder in it");
        let file = root.join("service/src/main.py");
        let found = Environment::for_file(&file, root).expect("the one of the project");
        assert_eq!((found.folder.clone(), found.version.as_deref()), (root.join(".venv"), Some("3.15.2")));
        make(&root.join("service"), &[]);
        assert_eq!(Environment::for_file(&file, root).expect("its own").folder, root.join("service/.venv"));
        // One that lies around the project isn't of it.
        assert_eq!(Environment::for_file(&root.join("other/main.py"), &root.join("other")), None);
        fs::remove_file(found.python).expect("without its Python");
        assert_eq!(Environment::of(root), None);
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
