//! Which version of .NET or Python the files around a source file ask for, whether it is there, and what installs one that fits.
//!
//! Everything is read from files and folders, nothing here starts a program. Without a word from the project the newest version
//! with long support is offered, and where none that is known fits, only what the project asks for is said.

use std::path::{Path, PathBuf};
use std::str::FromStr;

use pep440_rs::{Version, VersionSpecifiers};

use super::catalog::locate_on_path;
use super::dotnet::WantedSdk;
use super::python::{Pythons, Source};

/// What is offered where a project doesn't say anything.
pub const USUAL_DOTNET: u32 = 10;
pub const USUAL_PYTHON: &str = "3.13";
/// The versions of Python that can be installed, in the order in which they are offered. A new one is no reason to leave the usual
/// one, as packages take a while to have it.
const PYTHONS: [&str; 6] = [USUAL_PYTHON, "3.14", "3.12", "3.11", "3.10", "3.9"];

/// What a button installs, and how.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Package {
    pub name: String,
    /// `None` where only the system's own manager knows what it has.
    pub command: Option<String>,
}

impl Package {
    #[must_use]
    pub fn of_dotnet(wanted: Option<&WantedSdk>) -> Self {
        let major = wanted.map_or(USUAL_DOTNET, |wanted| wanted.major);
        let exact = wanted.and_then(|wanted| wanted.exact.as_deref());
        // Before 5 there was .NET Core, whose packages go by other names.
        let is_known = cfg!(windows) && major >= 5;
        Self {
            name: format!(".NET SDK {}", exact.map_or_else(|| major.to_string(), str::to_owned)),
            command: is_known.then(|| format!("winget install -e --id Microsoft.DotNet.SDK.{major}{}", exact.map(|exact| format!(" --version {exact}")).unwrap_or_default())),
        }
    }

    /// `None` when no version that is known fits. Without a wish of the project the command is the usual one of the system.
    #[must_use]
    pub fn of_python(wanted: Option<&WantedPython>) -> Option<Self> {
        let version = PYTHONS.into_iter().find(|version| wanted.is_none_or(|wanted| wanted.allows(version)))?;
        let command = if cfg!(windows) {
            Some(format!("winget install -e --id Python.Python.{version}"))
        } else if cfg!(target_os = "macos") && wanted.is_some() {
            Some(format!("brew install python@{version}"))
        } else {
            None
        };
        Some(Self { name: format!("Python {version}"), command })
    }
}

/// The versions of Python that a project runs with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WantedPython {
    /// As it stands there, such as `>=3.10,<3.13`.
    pub says: String,
    /// The file that says it.
    pub by: String,
    versions: VersionSpecifiers,
}

impl WantedPython {
    /// The nearest `.python-version` or `pyproject.toml` around `file` that says it, up to eight folders up.
    #[must_use]
    pub fn of(file: &Path) -> Option<Self> {
        const LEVELS: usize = 8;
        file.ancestors().skip(1).take(LEVELS).find_map(|folder| Self::of_pin(folder).or_else(|| Self::of_project(folder)))
    }

    fn of_pin(folder: &Path) -> Option<Self> {
        const FILE: &str = ".python-version";
        let text = std::fs::read_to_string(folder.join(FILE)).ok()?;
        let pin = text.lines().map(str::trim).find(|line| !line.is_empty() && !line.starts_with('#'))?;
        // It may also be the name of an environment. The last number changes nothing for a program.
        let version = Version::from_str(pin).ok()?;
        let [major, minor, ..] = *version.release() else { return None };
        let versions = VersionSpecifiers::from_str(&format!("=={major}.{minor}.*")).ok()?;
        Some(Self { says: format!("{major}.{minor}"), by: FILE.to_owned(), versions })
    }

    fn of_project(folder: &Path) -> Option<Self> {
        const FILE: &str = "pyproject.toml";
        let table: toml::Table = std::fs::read_to_string(folder.join(FILE)).ok()?.parse().ok()?;
        let says = table.get("project")?.get("requires-python")?.as_str()?;
        Some(Self { says: says.to_owned(), by: FILE.to_owned(), versions: VersionSpecifiers::from_str(says).ok()? })
    }

    /// Whether a version fits. `3.13` stands for the newest one of them.
    #[must_use]
    pub fn allows(&self, version: &str) -> bool {
        let is_short = version.split('.').count() == 2;
        let version = if is_short { format!("{version}.999") } else { version.to_owned() };
        Version::from_str(&version).is_ok_and(|version| self.versions.contains(&version))
    }
}

/// What a source file needs, against what is there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fit {
    /// The version that runs the file, when it isn't the one of the machine.
    pub own: Option<String>,
    /// What is missing, such as `10 required by Shop.csproj`. `None` when all is well or no file asks for anything.
    pub unmet: Option<String>,
    /// Another one that is installed fits and only has to be chosen.
    pub other_fits: bool,
    pub package: Option<Package>,
}

impl Fit {
    #[must_use]
    pub fn of_dotnet(file: &Path) -> Self {
        let installed = locate_on_path("dotnet").and_then(|dotnet| installed_sdks(&dotnet));
        Self::between(WantedSdk::of(file).as_ref(), installed.as_deref())
    }

    /// With the versions that are installed, `None` when nobody knows them.
    fn between(wanted: Option<&WantedSdk>, installed: Option<&[String]>) -> Self {
        let missing = wanted.filter(|wanted| installed.is_none_or(|installed| !wanted.is_met_by(installed)));
        let version = |wanted: &WantedSdk| wanted.exact.clone().unwrap_or_else(|| wanted.major.to_string());
        Self {
            own: None,
            unmet: missing.map(|wanted| format!("{} required by {}", version(wanted), wanted.by)),
            other_fits: false,
            package: Some(Package::of_dotnet(wanted)),
        }
    }

    #[must_use]
    pub fn of_python(file: &Path, pythons: &Pythons) -> Self {
        let wanted = WantedPython::of(file);
        let used = pythons.for_place(file);
        let version = used.version();
        let is_unmet = |wanted: &&WantedPython| used.path().is_none() || version.as_deref().is_some_and(|version| !wanted.allows(version));
        let missing = wanted.as_ref().filter(is_unmet);
        let fits = |wanted: &WantedPython| pythons.found_for(file).iter().filter_map(|python| python.version()).any(|version| wanted.allows(&version));
        Self {
            own: version.filter(|_| used.source != Source::Machine),
            unmet: missing.map(|wanted| format!("{} required by {}", wanted.says, wanted.by)),
            other_fits: missing.is_some_and(fits),
            package: Package::of_python(wanted.as_ref()),
        }
    }
}

/// The versions in the `sdk` folder beside `dotnet`, `None` when it can't be read.
#[must_use]
pub fn installed_sdks(dotnet: &Path) -> Option<Vec<String>> {
    let real: PathBuf = dotnet.canonicalize().ok()?;
    let entries = std::fs::read_dir(real.parent()?.join("sdk")).ok()?;
    let names = entries.flatten().map(|entry| entry.file_name().to_string_lossy().into_owned());
    Some(names.filter(|name| name.starts_with(|c: char| c.is_ascii_digit())).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::targets::tests::write;

    /// It was .NET SDK 9 for every project.
    #[test]
    fn the_sdk_that_is_offered_is_the_one_that_the_project_needs() {
        let folder = tempfile::tempdir().expect("a folder");
        let root = folder.path();
        write(root, "App/App.csproj", "<Project Sdk=\"Microsoft.NET.Sdk\"><PropertyGroup><TargetFramework>net11.0</TargetFramework></PropertyGroup></Project>");
        let file = write(root, "App/Program.cs", "");
        let nine = ["9.0.304".to_owned()];
        let fit = |installed: &[String]| Fit::between(WantedSdk::of(&file).as_ref(), Some(installed));
        assert_eq!(fit(&nine).unmet.as_deref(), Some("11 required by App.csproj"));
        assert_eq!(fit(&nine).package.expect("it can be installed").name, ".NET SDK 11");
        assert_eq!(fit(&["11.0.100".to_owned()]).unmet, None);

        write(root, "global.json", r#"{ "sdk": { "version": "8.0.303" } }"#);
        let pinned = fit(&nine).package.expect("it can be installed");
        assert_eq!(pinned.name, ".NET SDK 8.0.303");
        if cfg!(windows) {
            assert_eq!(pinned.command.as_deref(), Some("winget install -e --id Microsoft.DotNet.SDK.8 --version 8.0.303"));
        }
        assert_eq!(Package::of_dotnet(None).name, ".NET SDK 10");
        let alone = write(root, "Notes/notes.cs", "");
        std::fs::remove_file(root.join("global.json")).expect("gone");
        assert_eq!(WantedSdk::of(&alone), None);
    }

    /// It was Python 3.12 for every project.
    #[test]
    fn the_python_that_is_offered_is_one_that_the_project_allows() {
        let folder = tempfile::tempdir().expect("a folder");
        let root = folder.path();
        let file = write(root, "shop/main.py", "");
        assert_eq!(WantedPython::of(&file), None);
        assert_eq!(Package::of_python(None).expect("one").name, "Python 3.13");
        let offered = |says: &str| {
            write(root, "shop/pyproject.toml", &format!("[project]\nname = \"shop\"\nrequires-python = \"{says}\"\n"));
            let wanted = WantedPython::of(&file).expect("the project says it");
            assert_eq!((wanted.says.as_str(), wanted.by.as_str()), (says, "pyproject.toml"));
            Package::of_python(Some(&wanted)).map(|package| package.name)
        };
        assert_eq!(offered(">=3.10,<3.13").as_deref(), Some("Python 3.12"));
        assert_eq!(offered(">=3.14").as_deref(), Some("Python 3.14"));
        assert_eq!(offered(">=3.9").as_deref(), Some("Python 3.13"));
        assert_eq!(offered(">=3.99"), None, "nothing is offered that wouldn't do");
        write(root, "shop/.python-version", "# of the team\n3.11.4\n");
        let pinned = WantedPython::of(&file).expect("it is pinned");
        assert!(pinned.allows("3.11.9") && !pinned.allows("3.12") && pinned.by == ".python-version");
        write(root, "shop/.python-version", "shop-env\n");
        assert_eq!(WantedPython::of(&file).expect("the other file says it").by, "pyproject.toml");
    }

    #[test]
    fn an_environment_with_the_wrong_python_is_said() {
        let folder = tempfile::tempdir().expect("a folder");
        let root = folder.path();
        let file = write(root, "main.py", "");
        write(root, "pyproject.toml", "[project]\nrequires-python = \"<3.13\"\n");
        crate::tools::python::tests::make(root, &[]);
        let mut pythons = Pythons { roots: vec![root.to_path_buf()], ..Pythons::default() };
        pythons.trusted.insert(crate::settings::workspace_trust_key(root));
        let fit = Fit::of_python(&file, &pythons);
        assert_eq!((fit.own.as_deref(), fit.unmet.as_deref()), (Some("3.15.2"), Some("<3.13 required by pyproject.toml")));
        write(root, "pyproject.toml", "[project]\nrequires-python = \">=3.13\"\n");
        assert_eq!(Fit::of_python(&file, &pythons).unmet, None);
    }
}
