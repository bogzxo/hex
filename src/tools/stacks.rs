//! The popular stacks: what a project is built with beside its language, and what that changes about running, debugging and testing it.
//!
//! All of it is data in `table.json`. A stack is recognized by the packages that a project asks for, by a file, or by what stands in
//! its source. Only the files of the project are read, nothing is started, so it works before a folder is trusted. The first stack of
//! the table that fits names the project, so one that is built upon another one stands in front of it: Next.js before React.

mod marks;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, OnceLock};

use regex::Regex;
use serde::{Deserialize, Deserializer};

use super::catalog::{DiscoveredTarget, ProjectKind};

pub use marks::{Marks, of_package, of_project};

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Table {
    pub stacks: Vec<Stack>,
    pub files: Vec<ByFile>,
}

/// What belongs to no project of a language and has commands of its own, such as Docker Compose.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ByFile {
    pub name: String,
    /// The first of these in a folder counts. `{file}` in a command stands for it.
    pub files: Vec<String>,
    pub tasks: Vec<More>,
}

impl ByFile {
    /// Its file in `folder`.
    #[must_use]
    pub fn find(&self, folder: &Path) -> Option<&str> {
        self.files.iter().map(String::as_str).find(|file| folder.join(file).is_file())
    }
}

/// What a person sees of a project that runs.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Shows {
    #[default]
    Terminal,
    /// It answers at an address.
    Server,
    /// The same, and code of the project runs in the browser too.
    Page,
    Window,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Stack {
    pub id: String,
    pub name: String,
    /// The kind of project that it is a part of.
    pub kind: ProjectKind,
    pub needs: Needs,
    /// It comes along with another stack and changes nothing about how the project is run, such as Tailwind CSS.
    #[serde(default)]
    pub is_beside: bool,
    #[serde(default)]
    pub shows: Shows,
    /// The argument with which its window, a browser itself, takes a debugger at `{port}` of this machine.
    #[serde(default)]
    pub window_port: Option<String>,
    /// The stack of the program that shows this page in its window, such as the half in Rust of Tauri. The scripts start both, while the
    /// debugger starts each by itself.
    #[serde(default)]
    pub opens: Option<String>,
    /// The browser in its window is WebView2 where that is Windows, which takes a debugger for the page.
    #[serde(default)]
    pub is_webview2: bool,
    /// It has nothing that starts it. Hex serves its files itself, and loads the page again when one changes.
    #[serde(default)]
    pub is_served: bool,
    /// The scripts of a `package.json` that start it, each with its arguments. Without one the usual names count.
    #[serde(default)]
    pub scripts: Vec<Vec<String>>,
    /// The file with the application, for what is run through another program.
    #[serde(default)]
    pub begins: Option<Holds>,
    /// The command that runs it. `{python}`, `{file}`, `{module}` and `{object}` are filled in.
    #[serde(default)]
    pub run: Vec<String>,
    /// What the debugger is given in place of a file: a script or `-m` with a module, then the arguments. It leaves out what loads
    /// changed code again, as that would run beside the debugger.
    #[serde(default)]
    pub debug: Vec<String>,
    /// The command for its tests in place of the usual one of the language.
    #[serde(default)]
    pub test: Vec<String>,
    /// Packages with which the usual one of the language is meant all the same.
    #[serde(default)]
    pub test_unless: Vec<String>,
    /// The program of a package of Node.js that runs its tests, for one that has to build them first.
    #[serde(default)]
    pub tests_with: Option<TestsWith>,
    /// More commands of it for the list of tasks.
    #[serde(default)]
    pub tasks: Vec<More>,
    /// How it says the port it listens on, where it doesn't write down an address.
    #[serde(default)]
    pub port: Option<Pattern>,
    /// Its programs do little without arguments, so the list of configurations offers to enter some.
    #[serde(default)]
    pub asks_arguments: bool,
    /// The task of Gradle and the goal of Maven that run it.
    #[serde(default)]
    pub gradle: Option<String>,
    #[serde(default)]
    pub maven: Option<String>,
    /// How the names of its Java libraries begin that only run as modules, also for a program that is no module.
    #[serde(default)]
    pub as_modules: Vec<String>,
    /// The language servers of the catalog that its projects have beside the usual ones or in place of them.
    #[serde(default)]
    pub servers: Vec<String>,
    /// What the usual servers are told in its projects, by their names.
    #[serde(default)]
    pub settings: HashMap<String, serde_json::Value>,
}

/// A program that runs tests with vitest inside, and reports them as vitest does.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TestsWith {
    pub package: String,
    pub arguments: Vec<String>,
    /// What makes it write the report to `{report}`.
    pub report: Vec<String>,
    /// What makes it run only the tests whose names match `{pattern}`.
    pub only: String,
}

/// One of these is enough.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Needs {
    /// Packages in small letters, for .NET also the SDK and properties that are `true`.
    #[serde(default)]
    pub any: Vec<String>,
    #[serde(default)]
    pub file: Option<String>,
    #[serde(default)]
    pub source: Option<Holds>,
}

/// The first of some files in which a text stands.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Holds {
    /// From the folder of the project. A part that is `*` stands for each folder there.
    pub files: Vec<String>,
    pub holds: Pattern,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct More {
    pub name: String,
    pub command: Vec<String>,
}

/// A regular expression that is only prepared once it is used.
#[derive(Debug)]
pub struct Pattern {
    text: String,
    made: OnceLock<Option<Regex>>,
}

impl<'de> Deserialize<'de> for Pattern {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        Ok(Self { text: String::deserialize(from)?, made: OnceLock::new() })
    }
}

impl Pattern {
    fn regex(&self) -> Option<&Regex> {
        self.made.get_or_init(|| Regex::new(&self.text).ok()).as_ref()
    }

    /// The first group that something was found for, empty for a pattern without groups.
    #[must_use]
    pub fn find(&self, text: &str) -> Option<String> {
        let found = self.regex()?.captures(text)?;
        Some(found.iter().skip(1).flatten().next().map(|group| group.as_str().to_owned()).unwrap_or_default())
    }
}

impl PartialEq for Stack {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

impl Eq for Stack {}

static TABLE: LazyLock<Table> = LazyLock::new(|| serde_json::from_str(include_str!("stacks/table.json")).expect("the table of stacks is whole"));

#[must_use]
pub fn table() -> &'static Table {
    &TABLE
}

#[must_use]
pub fn stack(id: &str) -> Option<&'static Stack> {
    TABLE.stacks.iter().find(|stack| stack.id == id)
}

/// Whether a file of this name alone makes a folder a project of `kind`.
#[must_use]
pub fn is_project_file(kind: ProjectKind, name: &str) -> bool {
    TABLE.stacks.iter().any(|stack| stack.kind == kind && !stack.is_beside && stack.needs.file.as_deref() == Some(name))
}

/// Where the application of a project stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Begin {
    pub file: PathBuf,
    /// The file from the folder of the project, with slashes.
    relative: String,
    /// What the pattern of the stack found in it, such as the name of the application.
    object: String,
}

impl Begin {
    /// The project file itself, for a stack that isn't run through another program.
    #[must_use]
    pub fn of_manifest(manifest: &Path) -> Self {
        Self { file: manifest.to_path_buf(), relative: manifest.file_name().unwrap_or_default().to_string_lossy().into_owned(), object: String::new() }
    }

    /// The folder of the file from the folder of the project, empty for the same one.
    #[must_use]
    pub fn inside(&self) -> &str {
        self.relative.rsplit_once('/').map_or("", |(folder, _)| folder)
    }

    /// The file as Python imports it from the folder of the project.
    fn module(&self) -> String {
        let path = self.relative.strip_suffix(".py").unwrap_or(&self.relative);
        path.strip_suffix("/__init__").unwrap_or(path).replace('/', ".")
    }
}

impl Holds {
    /// The first file that has the text, in the order of the list.
    fn find(&self, folder: &Path) -> Option<Begin> {
        self.files.iter().flat_map(|pattern| files_of(folder, pattern)).find_map(|(relative, file)| {
            let object = self.holds.find(&std::fs::read_to_string(&file).ok()?)?;
            Some(Begin { file, relative, object })
        })
    }
}

/// The files that `pattern` stands for, with their paths from `folder`.
fn files_of(folder: &Path, pattern: &str) -> Vec<(String, PathBuf)> {
    const MOST: usize = 40;
    let mut found = vec![(String::new(), folder.to_path_buf())];
    for part in pattern.split('/') {
        found = found
            .into_iter()
            .flat_map(|(relative, path)| {
                let named = |name: &str| (if relative.is_empty() { name.to_owned() } else { format!("{relative}/{name}") }, path.join(name));
                if part != "*" {
                    return vec![named(part)];
                }
                let folders = std::fs::read_dir(&path).into_iter().flatten().flatten().filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()));
                let names = folders.filter_map(|entry| entry.file_name().into_string().ok());
                let mut names: Vec<String> = names.filter(|name| !name.starts_with('.') && !["node_modules", "venv", "env", "tests", "__pycache__"].contains(&name.as_str())).collect();
                names.sort();
                names.iter().take(MOST).map(|name| named(name)).collect()
            })
            .collect();
    }
    found.retain(|(_, path)| path.is_file());
    found
}

impl Stack {
    fn is_in(&self, folder: &Path, marks: &Marks) -> bool {
        self.needs.any.iter().any(|mark| marks.contains(mark.as_str()))
            || self.needs.file.as_ref().is_some_and(|file| folder.join(file).is_file())
            || self.needs.source.as_ref().is_some_and(|source| source.find(folder).is_some())
    }

    /// Where the application stands, for a stack that is run through a program of its own.
    #[must_use]
    pub fn begin(&self, folder: &Path) -> Option<Begin> {
        self.begins.as_ref()?.find(folder)
    }

    /// A command of the table for this project.
    #[must_use]
    pub fn fill(&self, command: &[String], begin: Option<&Begin>, python: &str) -> Vec<String> {
        let of = |word: &String| {
            let word = word.replace("{python}", python);
            match begin {
                Some(begin) => word.replace("{module}", &begin.module()).replace("{object}", &begin.object).replace("{file}", &begin.relative),
                None => word,
            }
        };
        command.iter().map(of).collect()
    }
}

/// What a project is built with.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Found {
    /// The one that names it.
    pub main: Option<&'static Stack>,
    pub beside: Vec<&'static Stack>,
}

impl Found {
    /// `Next.js, Tailwind CSS`, empty for a project with none.
    #[must_use]
    pub fn names(&self) -> String {
        self.main.iter().chain(&self.beside).map(|stack| stack.name.as_str()).collect::<Vec<_>>().join(", ")
    }
}

/// The stacks of the project of `kind` in `folder`, whose packages are `marks`.
#[must_use]
pub fn find(kind: ProjectKind, folder: &Path, marks: &Marks) -> Found {
    let mut found = Found::default();
    for stack in TABLE.stacks.iter().filter(|stack| stack.kind == kind) {
        if !stack.is_beside && found.main.is_some() || !stack.is_in(folder, marks) {
            continue;
        }
        if stack.is_beside {
            found.beside.push(stack);
        } else {
            found.main = Some(stack);
        }
    }
    found
}

/// The stacks with something for the language server of `path`, of every project of Node.js between it and the open folder.
#[must_use]
pub fn around(path: &Path, open: &[PathBuf]) -> Vec<&'static Stack> {
    let Some(root) = open.iter().filter(|root| path.starts_with(root)).max_by_key(|root| root.as_os_str().len()) else { return Vec::new() };
    let mut found = Vec::new();
    for folder in path.ancestors().skip(1).take_while(|folder| folder.starts_with(root)) {
        let manifest = folder.join("package.json");
        if !manifest.is_file() {
            continue;
        }
        let marks = of_project(ProjectKind::NodeTypeScript, &manifest);
        let has = |stack: &&Stack| stack.kind == ProjectKind::NodeTypeScript && !(stack.servers.is_empty() && stack.settings.is_empty()) && stack.is_in(folder, &marks);
        found.extend(TABLE.stacks.iter().filter(has));
    }
    found
}

/// What runs the tests of the package in `folder` in place of the usual programs.
#[must_use]
pub fn tests_with(folder: &Path) -> Option<&'static TestsWith> {
    let marks = of_project(ProjectKind::NodeTypeScript, &folder.join("package.json"));
    let mut stacks = TABLE.stacks.iter().filter(|stack| stack.kind == ProjectKind::NodeTypeScript);
    stacks.find_map(|stack| stack.tests_with.as_ref().filter(|_| stack.is_in(folder, &marks)))
}

/// The same for the project file `manifest`.
#[must_use]
pub fn of_manifest(kind: ProjectKind, manifest: &Path) -> Found {
    let Some(folder) = manifest.parent() else { return Found::default() };
    find(kind, folder, &of_project(kind, manifest))
}

/// Writes to each target which stack its project is built with.
pub fn name_targets(targets: &mut [DiscoveredTarget]) {
    let mut known: HashMap<PathBuf, Option<String>> = HashMap::new();
    for target in targets.iter_mut().filter(|target| target.stack.is_none()) {
        // A program in Python may begin further down than its project.
        let manifest = if target.kind == ProjectKind::Python { target.working_directory.join("pyproject.toml") } else { target.manifest_path.clone() };
        let find = || of_manifest(target.kind, &manifest).main.map(|stack| stack.id.clone());
        target.stack.clone_from(known.entry(manifest.clone()).or_insert_with(find));
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;
    use crate::tools::targets::tests::write;

    #[test]
    fn the_table_is_whole() {
        let mut ids = HashSet::new();
        for stack in &table().stacks {
            let id = &stack.id;
            assert!(ids.insert(id), "{id} is there twice");
            let is_found = !stack.needs.any.is_empty() || stack.needs.file.is_some() || stack.needs.source.is_some();
            assert!(is_found || stack.is_served, "{id} is never found"); // a plain page is one that nothing else serves
            assert!(stack.needs.any.iter().all(|mark| *mark == mark.to_lowercase()), "{id}");
            let patterns = [stack.needs.source.as_ref().map(|one| &one.holds), stack.begins.as_ref().map(|one| &one.holds), stack.port.as_ref()];
            assert!(patterns.into_iter().flatten().all(|pattern| pattern.regex().is_some()), "{id} has a wrong pattern");
            let words = stack.run.iter().chain(&stack.debug).chain(&stack.test).chain(stack.tasks.iter().flat_map(|task| &task.command));
            let is_filled = words.into_iter().any(|word| ["{file}", "{module}", "{object}"].iter().any(|place| word.contains(place)));
            assert!(!is_filled || stack.begins.is_some() || stack.kind == ProjectKind::DotNet, "{id} doesn't know its file");
        }
    }

    /// Each stack by the file that it is known by, and in what order they go when a project has several.
    #[test]
    fn a_project_is_named_by_what_it_is_built_with() {
        let folder = tempfile::tempdir().expect("a folder");
        let cases: &[(ProjectKind, &str, &str, &str)] = &[
            (ProjectKind::NodeTypeScript, "package.json", r#"{ "dependencies": { "next": "16", "react-dom": "19" }, "devDependencies": { "tailwindcss": "4" } }"#, "Next.js, Tailwind CSS"),
            (ProjectKind::NodeTypeScript, "package.json", r#"{ "dependencies": { "react-dom": "19" }, "devDependencies": { "vite": "8" } }"#, "React"),
            (ProjectKind::NodeTypeScript, "package.json", r#"{ "devDependencies": { "@sveltejs/kit": "3", "svelte": "5", "vite": "8" } }"#, "SvelteKit"),
            (ProjectKind::NodeTypeScript, "package.json", r#"{ "name": "vue" }"#, ""),
            (ProjectKind::Python, "requirements.txt", "# web\nFastAPI[standard] >= 0.170\nuvicorn\n", "FastAPI"),
            (ProjectKind::Python, "pyproject.toml", "[project]\nname = \"shop\"\ndependencies = [\"Flask>=3\", \"pandas\"]\n", "Flask, pandas"),
            (ProjectKind::Python, "pyproject.toml", "[tool.poetry.dependencies]\npython = \"^3.13\"\ndjango = \"^6\"\n", "Django"),
            (ProjectKind::DotNet, "Shop.csproj", "<Project Sdk=\"Microsoft.NET.Sdk.Web\"><ItemGroup><PackageReference Include=\"Microsoft.EntityFrameworkCore.Sqlite\" /></ItemGroup></Project>", "ASP.NET Core, EF Core"),
            (ProjectKind::DotNet, "Shop.csproj", "<Project Sdk=\"Microsoft.NET.Sdk\"><PropertyGroup><UseWPF>true</UseWPF></PropertyGroup></Project>", "WPF"),
            (ProjectKind::DotNet, "Shop.csproj", "<Project Sdk=\"Microsoft.NET.Sdk\"><PropertyGroup><UseWPF>false</UseWPF></PropertyGroup></Project>", ""),
            (ProjectKind::Cargo, "Cargo.toml", "[package]\nname = \"shop\"\n[dependencies]\naxum = \"0.8\"\n", "Axum"),
            (ProjectKind::Go, "go.mod", "module example.com/shop\n\ngo 1.27\n\nrequire (\n\tgithub.com/go-chi/chi/v5 v5.5.0\n\tgithub.com/x/y v1.0.0 // indirect\n)\n", "chi"),
            (ProjectKind::CMake, "CMakeLists.txt", "find_package(Qt6 REQUIRED COMPONENTS Widgets)\nfind_package(GTest)\n", "Qt, GoogleTest"),
            (ProjectKind::Dub, "dub.json", r#"{ "name": "shop", "dependencies": { "vibe-d": "~>0.10" } }"#, "vibe.d"),
            (ProjectKind::Dub, "dub.sdl", "name \"shop\"\ndependency \"vibe-d\" version=\"~>0.10\"\n", "vibe.d"),
            (ProjectKind::Java, "build.gradle.kts", "plugins {\n    id(\"org.springframework.boot\") version \"4.1.0\"\n}\n", "Spring Boot"),
            (ProjectKind::Java, "pom.xml", "<project><parent><artifactId>spring-boot-starter-parent</artifactId></parent></project>", "Spring Boot"),
        ];
        for (at, (kind, file, text, name)) in cases.iter().enumerate() {
            let manifest = write(folder.path(), &format!("{at}/{file}"), text);
            assert_eq!(of_manifest(*kind, &manifest).names(), *name, "{file}: {text}");
        }
        // What isn't in the project file is in the source.
        let module = write(folder.path(), "http/go.mod", "module example.com/shop\n");
        write(folder.path(), "http/main.go", "package main\n\nfunc main() { http.ListenAndServe(\":8080\", nil) }\n");
        assert_eq!(of_manifest(ProjectKind::Go, &module).names(), "net/http");
    }

    #[test]
    fn the_application_is_found_where_people_put_it() {
        let folder = tempfile::tempdir().expect("a folder");
        let line = |id: &str, at: &str| {
            let stack = stack(id).expect("a stack");
            let begin = stack.begin(&folder.path().join(at)).unwrap_or_else(|| panic!("{id} in {at}"));
            stack.fill(&stack.run, Some(&begin), "python").join(" ")
        };
        write(folder.path(), "one/main.py", "from fastapi import FastAPI\n\napi: FastAPI = FastAPI(title=\"Shop\")\n");
        assert_eq!(line("fastapi", "one"), "python -m uvicorn main:api --reload");
        write(folder.path(), "two/app/main.py", "import fastapi\napp = fastapi.FastAPI()\n");
        write(folder.path(), "two/main.py", "print('another one')\n");
        assert_eq!(line("fastapi", "two"), "python -m uvicorn app.main:app --reload");
        write(folder.path(), "three/shop/__init__.py", "def create_app(test_config=None):\n    app = Flask(__name__)\n");
        assert_eq!(line("flask", "three"), "python -m flask --app shop:create_app run --debug");
        write(folder.path(), "four/manage.py", "os.environ.setdefault('DJANGO_SETTINGS_MODULE', 'shop.settings')\n");
        assert_eq!(line("django", "four"), "python manage.py runserver");
        assert_eq!(stack("fastapi").expect("a stack").begin(&folder.path().join("four")), None);
    }
}
