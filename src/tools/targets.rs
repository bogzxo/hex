//! What the project files of a folder give to run, to test or only to build. Read from the files, nothing is started.
//!
//! F5, the list beside the Run button and the commands of a project all begin here, so a library is never something to run.

use std::path::{Path, PathBuf};

use super::cargo::Manifest;
use super::catalog::{DiscoveredTarget, Does, ProjectKind};
use super::dotnet::Project;
use super::stacks::{self, Stack};

/// Files that a program in Python begins with, the usual ones first.
const PYTHON_STARTS: [&str; 6] = ["main.py", "app.py", "run.py", "__main__.py", "src/main.py", "src/app.py"];

fn name_of(folder: &Path) -> String {
    folder.file_name().map_or_else(|| "project".to_owned(), |name| name.to_string_lossy().into_owned())
}

/// Something that isn't run, so no debugger is for it.
fn unstarted(name: String, kind: ProjectKind, does: Does, manifest: &Path) -> DiscoveredTarget {
    DiscoveredTarget {
        name,
        kind,
        adapter_id: None,
        manifest_path: manifest.to_path_buf(),
        working_directory: manifest.parent().unwrap_or(manifest).to_path_buf(),
        program_hint: None,
        does,
        which: None,
        is_default: false,
        stack: None,
    }
}

/// The page in `folder` that nothing else builds or serves.
#[must_use]
pub fn of_page(folder: &Path) -> Option<DiscoveredTarget> {
    let file = folder.join("index.html");
    file.is_file().then(|| page(&file, folder))
}

/// The page in `file`, served from `folder`.
#[must_use]
pub fn page(file: &Path, folder: &Path) -> DiscoveredTarget {
    DiscoveredTarget {
        adapter_id: Some("js-debug".to_owned()),
        is_default: true,
        stack: stacks::table().stacks.iter().find(|stack| stack.is_served).map(|stack| stack.id.clone()),
        working_directory: folder.to_path_buf(),
        ..unstarted(name_of(folder), ProjectKind::NodeTypeScript, Does::Run, file)
    }
}

#[must_use]
pub fn is_page(target: &DiscoveredTarget) -> bool {
    target.stack.as_deref().and_then(stacks::stack).is_some_and(|stack| stack.is_served)
}

/// The programs of the package in a `Cargo.toml`. A library is tested or built, and a manifest that only holds a workspace
/// together gives nothing.
#[must_use]
pub fn of_cargo(path: &Path) -> Vec<DiscoveredTarget> {
    let Some(manifest) = Manifest::read(path) else { return Vec::new() };
    let Some(package) = manifest.package.clone() else { return Vec::new() };
    if manifest.programs.is_empty() {
        let does = if has_rust_tests(path.parent().unwrap_or(path)) { Does::Test } else { Does::Build };
        return vec![unstarted(package, ProjectKind::Cargo, does, path)];
    }
    let target = |name: &String| DiscoveredTarget {
        adapter_id: Some("lldb-dap".to_owned()),
        which: Some(name.clone()),
        is_default: manifest.default_program.as_ref() == Some(name),
        ..unstarted(name.clone(), ProjectKind::Cargo, Does::Run, path)
    };
    manifest.programs.iter().map(|program| target(&program.name)).collect()
}

/// Whether the package in `folder` has tests, looked for in as many files as can be read in a moment.
fn has_rust_tests(folder: &Path) -> bool {
    const MOST_FILES: usize = 200;
    if std::fs::read_dir(folder.join("tests")).is_ok_and(|entries| entries.flatten().any(|entry| entry.path().extension().is_some_and(|ending| ending == "rs"))) {
        return true;
    }
    let (mut folders, mut read) = (vec![folder.join("src")], 0);
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() {
                folders.push(path);
            } else if path.extension().is_some_and(|ending| ending == "rs") {
                read += 1;
                if std::fs::read_to_string(&path).is_ok_and(|text| text.contains("#[test]") || text.contains("::test]")) {
                    return true;
                }
            }
            if read > MOST_FILES {
                return false;
            }
        }
    }
    false
}

/// What a `.csproj` or `.fsproj` gives. A program for several frameworks is there once for each that starts on this system.
#[must_use]
pub fn of_dotnet(path: &Path) -> Vec<DiscoveredTarget> {
    let name = path.file_stem().map_or_else(|| "app".to_owned(), |name| name.to_string_lossy().into_owned());
    let project = Project::read(path).unwrap_or_default();
    let does = project.does();
    if does != Does::Run {
        return vec![unstarted(name, ProjectKind::DotNet, does, path)];
    }
    let program = |name: String, framework: Option<&str>, is_default| DiscoveredTarget {
        // The debugger is for .NET, not for the .NET Framework that is a part of Windows.
        adapter_id: (!framework.or(project.frameworks.first().map(String::as_str)).is_some_and(|name| name.starts_with("net4"))).then(|| "netcoredbg".to_owned()),
        which: framework.map(str::to_owned),
        is_default,
        ..unstarted(name, ProjectKind::DotNet, Does::Run, path)
    };
    let here = project.frameworks_here();
    if project.frameworks.len() < 2 || here.is_empty() {
        return vec![program(name, None, true)];
    }
    here.iter().enumerate().map(|(at, framework)| program(format!("{name} ({framework})"), Some(framework), at == 0)).collect()
}

/// What the Python project in `folder` gives: the application of its stack, the script that it begins with, or its tests.
#[must_use]
pub fn of_python(folder: &Path, config: &Path, has_tests: bool) -> Option<DiscoveredTarget> {
    let stack = stacks::of_manifest(ProjectKind::Python, config).main.filter(|stack| !stack.run.is_empty());
    if let Some((stack, begin)) = stack.and_then(|stack| Some((stack, stack.begin(folder)?))) {
        return Some(DiscoveredTarget {
            adapter_id: Some("debugpy".to_owned()),
            working_directory: folder.to_path_buf(),
            is_default: true,
            stack: Some(stack.id.clone()),
            ..unstarted(name_of(folder), ProjectKind::Python, Does::Run, &begin.file)
        });
    }
    let begins = PYTHON_STARTS.iter().map(|name| folder.join(name)).find(|path| path.is_file());
    if let Some(script) = begins {
        return Some(DiscoveredTarget {
            adapter_id: Some("debugpy".to_owned()),
            working_directory: folder.to_path_buf(),
            is_default: true,
            ..unstarted(name_of(folder), ProjectKind::Python, Does::Run, &script)
        });
    }
    has_tests.then(|| unstarted(name_of(folder), ProjectKind::Python, Does::Test, config))
}

/// What a `pom.xml` or `build.gradle` gives. A project that only holds others together gives nothing.
#[must_use]
pub fn of_java(path: &Path) -> Option<DiscoveredTarget> {
    let folder = path.parent()?;
    let runs = java_start(path, stacks::of_manifest(ProjectKind::Java, path).main).is_some();
    let does = match (runs, folder.join("src/test").is_dir(), folder.join("src/main").is_dir()) {
        (true, ..) => Does::Run,
        (_, true, _) => Does::Test,
        (_, _, true) => Does::Build,
        _ => return None,
    };
    let adapter_id = runs.then(|| super::java::DEBUGGER.to_owned());
    Some(DiscoveredTarget { is_default: runs, adapter_id, ..unstarted(name_of(folder), ProjectKind::Java, does, path) })
}

/// The task of Gradle or the goal of Maven that runs the program of a project: the one of its stack, or the one of the plugin for
/// programs.
#[must_use]
pub fn java_start(manifest: &Path, stack: Option<&'static Stack>) -> Option<&'static str> {
    let text = std::fs::read_to_string(manifest).ok()?;
    if is_maven(manifest) {
        return stack.and_then(|stack| stack.maven.as_deref()).or_else(|| text.contains("exec-maven-plugin").then_some("exec:java"));
    }
    let is_program = text.lines().map(str::trim).any(|line| ["application", "id(\"application\")", "id 'application'", "id \"application\""].contains(&line));
    stack.and_then(|stack| stack.gradle.as_deref()).or_else(|| is_program.then_some("run"))
}

#[must_use]
pub fn is_maven(manifest: &Path) -> bool {
    manifest.extension().is_some_and(|ending| ending == "xml")
}

/// Whether a file has tests of Python by its name.
#[must_use]
pub fn is_python_test(path: &Path) -> bool {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    name.strip_suffix(".py").is_some_and(|name| name.starts_with("test_") || name.ends_with("_test"))
}

/// The one of several programs of a project that `file` belongs to: the program of `src/bin/till.rs`, or the folder of a program
/// in Go.
#[must_use]
pub fn belongs_to(target: ProjectKind, folder: &Path, which: Option<&str>, program: Option<&PathBuf>, file: &Path) -> bool {
    match target {
        ProjectKind::Cargo => which.is_some_and(|name| {
            let bin = folder.join("src").join("bin");
            file == bin.join(format!("{name}.rs")) || file.starts_with(bin.join(name))
        }),
        ProjectKind::Go => program.is_some_and(|program| file.parent() == Some(program.as_path())),
        _ => false,
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::tools::catalog::{ProjectSummary, ServerCatalog};

    pub(in crate::tools) fn write(root: &Path, file: &str, text: &str) -> PathBuf {
        let path = root.join(file);
        std::fs::create_dir_all(path.parent().expect("a parent")).expect("a folder");
        std::fs::write(&path, text).expect("written");
        path
    }

    pub(in crate::tools) fn found_in(root: &Path) -> ProjectSummary {
        ServerCatalog::default().discover_project(root)
    }

    fn said(summary: &ProjectSummary) -> Vec<(&str, Does, bool)> {
        let mut all: Vec<_> = summary.debug_targets.iter().map(|target| (target.name.as_str(), target.does, target.adapter_id.is_some())).collect();
        all.sort_by_key(|one| one.0.to_owned());
        all
    }

    /// Every one of them was something to run.
    #[test]
    fn libraries_and_tests_are_not_something_to_run() {
        let folder = tempfile::tempdir().expect("a folder");
        let root = folder.path();
        let csproj = |name: &str, inside: &str| write(root, &format!("{name}/{name}.csproj"), &format!("<Project Sdk=\"Microsoft.NET.Sdk\">{inside}</Project>"));
        csproj("Shop", "<PropertyGroup><OutputType>Exe</OutputType><TargetFramework>net10.0</TargetFramework></PropertyGroup>");
        csproj("Cart", "<PropertyGroup><TargetFramework>net10.0</TargetFramework></PropertyGroup>");
        csproj("Cart.Tests", "<ItemGroup><PackageReference Include=\"Microsoft.NET.Test.Sdk\" /></ItemGroup>");
        write(root, "Shop.slnx", "<Solution />");
        assert_eq!(said(&found_in(root)), [("Cart", Does::Build, false), ("Cart.Tests", Does::Test, false), ("Shop", Does::Run, true)]);
    }

    #[test]
    fn a_workspace_of_cargo_has_only_its_programs_to_run() {
        let folder = tempfile::tempdir().expect("a folder");
        let root = folder.path();
        write(root, "Cargo.toml", "[workspace]\nmembers = [\"crates/*\"]\n");
        write(root, "crates/shop/Cargo.toml", "[package]\nname = \"shop\"\n");
        write(root, "crates/shop/src/main.rs", "fn main() {}");
        write(root, "crates/shop/src/bin/till.rs", "fn main() {}");
        write(root, "crates/cart/Cargo.toml", "[package]\nname = \"shop-cart\"\n");
        write(root, "crates/cart/src/lib.rs", "#[cfg(test)]\nmod tests {\n    #[test]\n    fn adds() {}\n}\n");
        write(root, "crates/parts/Cargo.toml", "[package]\nname = \"parts\"\n");
        write(root, "crates/parts/src/lib.rs", "");
        assert_eq!(said(&found_in(root)), [("parts", Does::Build, false), ("shop", Does::Run, true), ("shop-cart", Does::Test, false), ("till", Does::Run, true)]);
    }

    #[test]
    fn a_program_for_several_frameworks_is_there_for_each() {
        let folder = tempfile::tempdir().expect("a folder");
        let path = write(folder.path(), "App/App.csproj", "<Project Sdk=\"Microsoft.NET.Sdk\"><PropertyGroup><OutputType>Exe</OutputType><TargetFrameworks>net9.0;net10.0</TargetFrameworks></PropertyGroup></Project>");
        let all = of_dotnet(&path);
        let said: Vec<_> = all.iter().map(|one| (one.name.as_str(), one.which.as_deref(), one.is_default)).collect();
        assert_eq!(said, [("App (net9.0)", Some("net9.0"), true), ("App (net10.0)", Some("net10.0"), false)]);
    }

    #[test]
    fn python_begins_with_a_script_or_has_only_tests() {
        let folder = tempfile::tempdir().expect("a folder");
        let root = folder.path();
        write(root, "shop/pyproject.toml", "");
        write(root, "shop/requirements.txt", "");
        let main = write(root, "shop/main.py", "");
        write(root, "cart/pyproject.toml", "");
        write(root, "cart/tests/test_cart.py", "");
        write(root, "parts/pyproject.toml", "");
        let summary = found_in(root);
        let mut all: Vec<_> = summary.debug_targets.iter().map(|one| (one.name.as_str(), one.does)).collect();
        all.sort_by_key(|one| one.0);
        assert_eq!(all, [("cart", Does::Test), ("shop", Does::Run)]);
        assert!(summary.debug_targets.iter().any(|one| one.manifest_path == main), "{:?}", summary.debug_targets);
    }
}
