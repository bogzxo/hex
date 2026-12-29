//! The packages that a project asks for, read from the files in which its language writes them down.

use std::collections::HashSet;
use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;
use serde_json::Value;

use crate::tools::catalog::ProjectKind;
use crate::tools::{dotnet, node};

/// The names of packages in small letters.
pub type Marks = HashSet<String>;

/// What the project file `manifest` asks for. Several files of a folder count together where a language has more than one.
#[must_use]
pub fn of_project(kind: ProjectKind, manifest: &Path) -> Marks {
    let folder = manifest.parent().unwrap_or(manifest);
    let text = || std::fs::read_to_string(manifest).unwrap_or_default();
    match kind {
        ProjectKind::NodeTypeScript => node::package(folder).map(|about| of_package(&about)).unwrap_or_default(),
        ProjectKind::Python => of_python(folder),
        ProjectKind::DotNet => dotnet::Project::read(manifest).map(|project| project.marks()).unwrap_or_default(),
        ProjectKind::Cargo => text().parse::<toml::Table>().map(|table| of_cargo(&table)).unwrap_or_default(),
        ProjectKind::Go => of_go(&text()),
        ProjectKind::CMake => groups(&CMAKE, &text()).chain(of_vcpkg(folder)).collect(),
        ProjectKind::Dub => of_dub(manifest, &text()),
        ProjectKind::Java => groups(&JAVA, &text()).collect(),
        ProjectKind::Hidl => Marks::new(),
    }
}

static CMAKE: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new(r"(?i)(?:find_package|FetchContent_Declare|CPMAddPackage)\s*\(\s*(?:NAME\s+)?([\w.-]+)").ok());
/// The plugins and the libraries of Gradle, and the artifacts of Maven.
static JAVA: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r#"(?:\bid\s*\(?\s*["']([\w.-]+)["']|<artifactId>\s*([\w.-]+)\s*</artifactId>|["'][\w.-]+:([\w.-]+)(?::[^"']*)?["'])"#).ok());

fn groups<'a>(form: &'static LazyLock<Option<Regex>>, text: &'a str) -> impl Iterator<Item = String> + use<'a> {
    form.iter().flat_map(move |form| form.captures_iter(text)).filter_map(|found| Some(found.iter().skip(1).flatten().next()?.as_str().to_lowercase()))
}

/// What a `package.json` asks for, for running it and for working on it.
#[must_use]
pub fn of_package(about: &Value) -> Marks {
    let all = ["dependencies", "devDependencies"].into_iter().filter_map(|key| about.get(key)?.as_object());
    all.flatten().map(|(name, _)| name.to_lowercase()).collect()
}

/// The name in front of a version, `fastapi` of `FastAPI[standard] >= 0.1`. Python takes `_` and `.` for `-`.
fn named(requirement: &str) -> Option<String> {
    let requirement = requirement.trim_start();
    let end = requirement.find(|c: char| !c.is_ascii_alphanumeric() && !"-_.".contains(c)).unwrap_or(requirement.len());
    let name = &requirement[..end];
    name.starts_with(|c: char| c.is_ascii_alphanumeric()).then(|| name.to_lowercase().replace(['_', '.'], "-"))
}

fn of_python(folder: &Path) -> Marks {
    let mut marks = Marks::new();
    for file in ["requirements.txt", "requirements-dev.txt", "requirements/base.txt"] {
        let text = std::fs::read_to_string(folder.join(file)).unwrap_or_default();
        marks.extend(text.trim_start_matches('\u{feff}').lines().filter_map(named));
    }
    let project = std::fs::read_to_string(folder.join("pyproject.toml")).unwrap_or_default();
    let Ok(project) = project.parse::<toml::Table>() else { return marks };
    let table = |path: &[&str]| path.iter().try_fold(&project, |table, key| table.get(*key)?.as_table());
    let texts = |list: &toml::Value| list.as_array().into_iter().flatten().filter_map(|one| named(one.as_str()?)).collect::<Vec<_>>();
    marks.extend(table(&["project"]).and_then(|project| project.get("dependencies")).map(texts).unwrap_or_default());
    for groups in [&["project", "optional-dependencies"][..], &["dependency-groups"]] {
        marks.extend(table(groups).into_iter().flatten().flat_map(|(_, list)| texts(list)));
    }
    marks.extend(table(&["tool", "poetry", "dependencies"]).into_iter().flatten().filter_map(|(name, _)| named(name)));
    marks
}

fn of_cargo(manifest: &toml::Table) -> Marks {
    let all = manifest.get("dependencies").and_then(toml::Value::as_table);
    all.into_iter().flatten().map(|(name, _)| name.to_lowercase()).collect()
}

/// The modules that the code itself imports, without the version that belongs to the path of a newer one.
fn of_go(text: &str) -> Marks {
    let lines = text.lines().map(str::trim).filter(|line| !line.ends_with("// indirect"));
    let modules = lines.filter_map(|line| line.strip_prefix("require ").unwrap_or(line).split_whitespace().next());
    let plain = |module: &str| match module.rsplit_once("/v") {
        Some((module, version)) if !version.is_empty() && version.chars().all(|c| c.is_ascii_digit()) => module.to_lowercase(),
        _ => module.to_lowercase(),
    };
    modules.filter(|module| module.contains('/')).map(plain).collect()
}

fn of_vcpkg(folder: &Path) -> Vec<String> {
    let text = std::fs::read_to_string(folder.join("vcpkg.json")).unwrap_or_default();
    let about: Value = serde_json::from_str(&text).unwrap_or_default();
    let all = about["dependencies"].as_array().into_iter().flatten();
    all.filter_map(|one| Some(one.as_str().or_else(|| one["name"].as_str())?.to_lowercase())).collect()
}

fn of_dub(manifest: &Path, text: &str) -> Marks {
    if manifest.extension().is_some_and(|ending| ending == "json") {
        let about: Value = serde_json::from_str(text).unwrap_or_default();
        return about["dependencies"].as_object().into_iter().flatten().map(|(name, _)| name.to_lowercase()).collect();
    }
    let lines = text.lines().filter_map(|line| line.trim_start().strip_prefix("dependency"));
    lines.filter_map(|line| Some(line.trim_start().strip_prefix('"')?.split('"').next()?.to_lowercase())).collect()
}
