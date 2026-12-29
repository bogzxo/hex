//! The commands that the projects of a folder really have: what builds, tests and runs them.
//!
//! There is one list. Run Task shows it, Configure Tasks writes it down, the build key takes the build from it, and F5 and Ctrl+F5
//! run the same commands. A script stands in it only if the `package.json` has it, and a test only if there is something to test.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use super::built::{self, NodeStart};
use super::cargo::Manifest;
use super::catalog::{DiscoveredTarget, Does, ProjectKind, ProjectSummary};
use super::cmake::Preparation;
use super::hidl::HIDL_PROJECT_FILE;
use super::launch::{LaunchConfiguration, ProgramCall, kind_label};
use super::node;
use super::stacks::{self, Begin};
use super::targets::is_maven;
use super::tasks::{HexTask, TaskGroup, TaskTerminal};

/// How the programs are called.
pub struct Programs<'a> {
    /// The Python of a folder.
    pub python: &'a dyn Fn(&Path) -> String,
    /// What starts HIDL, with the arguments that go before all others.
    pub hidl: Vec<String>,
    /// Whether a program is on this machine, for commands that need one that few people have.
    pub is_there: &'a dyn Fn(&str) -> bool,
}

impl Programs<'_> {
    /// By their names only, for a file that goes to other machines too.
    #[must_use]
    pub fn by_name() -> Programs<'static> {
        Programs { python: &|_| super::python::program().to_owned(), hidl: vec!["hidl".to_owned()], is_there: &|_| false }
    }
}

/// One command before it has its place in the list.
struct Found {
    name: String,
    group: TaskGroup,
    /// What it is a command of, such as `cargo`.
    of: &'static str,
    folder: PathBuf,
    call: ProgramCall,
    /// The name of the one that runs before, in the same folder.
    after: Option<&'static str>,
    /// Whether it may be the default one of its group.
    is_main: bool,
}

fn call(program: &str, arguments: &[&str]) -> ProgramCall {
    ProgramCall { program: program.to_owned(), arguments: arguments.iter().map(|&one| one.to_owned()).collect() }
}

/// What runs, tests or builds a configuration, started in its folder. `None` when nothing is known that does it, as for a program
/// of CMake that isn't built yet. HIDL has more to say to its programs, so F5 and Ctrl+F5 don't ask here for it.
#[must_use]
pub fn call_of(config: &LaunchConfiguration, programs: &Programs<'_>) -> Option<ProgramCall> {
    let folder = config.working_directory.as_path();
    let entry = relative(&config.entry, folder);
    let found = match (config.kind, config.does) {
        (ProjectKind::Cargo, does) => {
            if does != Does::Run {
                return Some(call("cargo", &[if does == Does::Test { "test" } else { "build" }]));
            }
            let manifest = Manifest::read(&config.entry)?;
            ProgramCall { program: "cargo".to_owned(), arguments: manifest.arguments("run", manifest.program(config.which.as_deref())?) }
        }
        (ProjectKind::DotNet, Does::Run) => {
            let mut arguments = vec!["run", "--project", &entry];
            if let Some(framework) = &config.which {
                arguments.extend(["--framework", framework]);
            }
            call("dotnet", &arguments)
        }
        (ProjectKind::DotNet, Does::Test) => call("dotnet", &["test", &entry]),
        (ProjectKind::DotNet, Does::Build) => call("dotnet", &["build", &entry]),
        (ProjectKind::Python, Does::Test) => tests_of_python(folder, &(programs.python)(folder)),
        (ProjectKind::Python, _) => {
            let python = (programs.python)(&config.entry);
            let of_stack = config.stack.filter(|stack| !stack.run.is_empty()).and_then(|stack| Some(of_words(stack.fill(&stack.run, Some(&stack.begin(folder)?), &python))));
            of_stack.unwrap_or_else(|| call(&python, &[&entry]))
        }
        (ProjectKind::NodeTypeScript, _) => match built::node_start(folder)? {
            NodeStart::Script { manager, name, arguments } => call(manager, &[&["run", name], &arguments[..]].concat()),
            NodeStart::File(file) => call("node", &[&relative(&file, folder)]),
        },
        (ProjectKind::Go, _) => {
            let of_folder = config.program.as_deref().map_or_else(|| ".".to_owned(), |program| relative(program, folder));
            call("go", &["run", &if of_folder == "." { of_folder } else { format!("./{of_folder}") }])
        }
        (ProjectKind::CMake, _) => call(&format!("./{}", relative(config.program.as_deref()?, folder)), &[]),
        (ProjectKind::Dub, _) => call("dub", &["run"]),
        (ProjectKind::Java, does) => of_java_tool(&config.entry, match does {
            Does::Run => super::targets::java_start(&config.entry, config.stack)?,
            Does::Test => "test",
            Does::Build => if is_maven(&config.entry) { "package" } else { "build" },
        }),
        (ProjectKind::Hidl, _) => of_hidl(programs, "run"),
    };
    Some(found)
}

/// The command whose first word is the program.
fn of_words(words: Vec<String>) -> ProgramCall {
    let mut words = words.into_iter();
    ProgramCall { program: words.next().unwrap_or_default(), arguments: words.collect() }
}

/// A task of Gradle or a goal of Maven, through the script that a project brings along for the version that it needs.
fn of_java_tool(manifest: &Path, does: &str) -> ProgramCall {
    let (script, otherwise) = if is_maven(manifest) { ("mvnw", "mvn") } else { ("gradlew", "gradle") };
    let above = manifest.ancestors().skip(1).take(4).position(|folder| folder.join(script).is_file());
    let program = above.map_or_else(|| otherwise.to_owned(), |levels| if levels == 0 { format!("./{script}") } else { format!("{}{script}", "../".repeat(levels)) });
    call(&program, &[does])
}

/// What stands between the command of a project and the arguments for its program.
#[must_use]
pub fn separator(kind: ProjectKind, program: &str) -> Option<&'static str> {
    match kind {
        ProjectKind::Cargo | ProjectKind::DotNet | ProjectKind::Dub | ProjectKind::Hidl => Some("--"),
        ProjectKind::NodeTypeScript if program == "npm" => Some("--"),
        _ => None,
    }
}

fn of_hidl(programs: &Programs<'_>, command: &str) -> ProgramCall {
    let (program, before) = programs.hidl.split_first().map_or(("hidl", &[][..]), |(program, before)| (program.as_str(), before));
    ProgramCall { program: program.to_owned(), arguments: before.iter().cloned().chain([command.to_owned()]).collect() }
}

/// A path as it is written in a command that runs in `folder`.
fn relative(path: &Path, folder: &Path) -> String {
    match path.strip_prefix(folder) {
        Ok(rest) if rest.as_os_str().is_empty() => ".".to_owned(),
        Ok(rest) => rest.to_string_lossy().replace('\\', "/"),
        Err(_) => path.to_string_lossy().into_owned(),
    }
}

/// pytest, unless the project has only tests of `unittest`, which comes with Python.
fn tests_of_python(folder: &Path, python: &str) -> ProgramCall {
    let says = |name: &str| std::fs::read_to_string(folder.join(name)).unwrap_or_default();
    let is_pytest = ["pytest.ini", "conftest.py", "tests/conftest.py"].iter().any(|name| folder.join(name).is_file())
        || ["pyproject.toml", "requirements.txt", "requirements-dev.txt", "setup.cfg", "tox.ini"].iter().any(|name| says(name).contains("pytest"));
    let below = |name: &str| std::fs::read_dir(folder.join(name)).into_iter().flatten().flatten().map(|entry| entry.path()).filter(|path| super::targets::is_python_test(path)).collect::<Vec<_>>();
    let (beside, inside) = (below(""), below("tests"));
    let mut all = beside.iter().chain(&inside).peekable();
    let is_unittest = all.peek().is_some() && all.all(|path| std::fs::read_to_string(path).is_ok_and(|text| text.contains("import unittest") || text.contains("from unittest")));
    if is_pytest || !is_unittest {
        return call(python, &["-m", "pytest"]);
    }
    if beside.is_empty() { call(python, &["-m", "unittest", "discover", "-s", "tests"]) } else { call(python, &["-m", "unittest"]) }
}

/// Whether a project is the outermost one of its kind, so that its commands do the ones below it as well.
fn is_outermost(manifest: &Path, all: &[PathBuf]) -> bool {
    let Some(folder) = manifest.parent() else { return true };
    !all.iter().any(|other| other.parent().is_some_and(|above| above != folder && folder.starts_with(above)))
}

/// The commands of everything that was found in a folder. The first of each group is the default one, but of several programs none
/// is.
#[must_use]
pub fn detected(summary: &ProjectSummary, programs: &Programs<'_>) -> Vec<HexTask> {
    let mut found = Vec::new();
    of_cargo(summary, programs, &mut found);
    of_dotnet(summary, &mut found);
    of_cmake(summary, &mut found);
    of_go(summary, &mut found);
    of_dub(summary, &mut found);
    of_python(summary, programs, &mut found);
    of_node(summary, &mut found);
    of_java(summary, &mut found);
    of_stacks(summary, programs, &mut found);
    of_files(summary, &mut found);
    for manifest in summary.hidl_files.iter().filter(|path| path.file_name().is_some_and(|name| name.eq_ignore_ascii_case(HIDL_PROJECT_FILE))) {
        let folder = manifest.parent().unwrap_or(&summary.root);
        for (name, command, group) in [("build", "check", TaskGroup::Build), ("test", "test", TaskGroup::Test)] {
            found.push(Found::new(name, group, ProjectKind::Hidl, folder, of_hidl(programs, command)));
        }
    }
    for target in summary.debug_targets.iter().filter(|target| target.does == Does::Run) {
        let config = LaunchConfiguration::of_target(target);
        if let Some(call) = call_of(&config, programs) {
            let mut run = Found::new("run", TaskGroup::Run, target.kind, &target.working_directory, call);
            // A script of a package goes by its own name.
            if target.kind == ProjectKind::NodeTypeScript && run.call.arguments.first().is_some_and(|first| first == "run") {
                continue;
            }
            run.after = (target.kind == ProjectKind::CMake).then_some("build");
            let of_its_project = |other: &&DiscoveredTarget| other.does == Does::Run && other.manifest_path == target.manifest_path;
            if summary.debug_targets.iter().filter(of_its_project).count() > 1 {
                run.name = format!("run {}", target.name);
            }
            found.push(run);
        }
    }
    in_order(summary, found)
}

impl Found {
    fn new(name: &str, group: TaskGroup, kind: ProjectKind, folder: &Path, call: ProgramCall) -> Self {
        Self { name: name.to_owned(), group, of: kind_label(kind), folder: folder.to_path_buf(), call, after: None, is_main: true }
    }
}

/// Gives each a name of its own and each group a default one. What lies further up in the folder goes first.
fn in_order(summary: &ProjectSummary, mut found: Vec<Found>) -> Vec<HexTask> {
    found.sort_by_key(|one| one.folder.components().count());
    let programs = found.iter().filter(|one| one.group == TaskGroup::Run && one.is_main).count();
    let mut names = HashSet::new();
    let mut have_default: Vec<TaskGroup> = Vec::new();
    let mut tasks = Vec::with_capacity(found.len());
    let named: Vec<String> = found
        .iter()
        .map(|one| {
            let folder = relative(&one.folder, &summary.root);
            let of_folder = format!("{} ({folder})", one.name);
            let of_kind = format!("{} ({})", one.name, one.of);
            let of_both = format!("{} ({}, {folder})", one.name, one.of);
            let choices = if folder == "." { [one.name.clone(), of_kind, of_both] } else { [one.name.clone(), of_folder, of_both] };
            let free = choices.into_iter().find(|name| !names.contains(name));
            let name = free.unwrap_or_else(|| format!("{} {}", one.name, names.len()));
            names.insert(name.clone());
            name
        })
        .collect();
    for (at, one) in found.iter().enumerate() {
        let is_group = matches!(one.group, TaskGroup::Build | TaskGroup::Test | TaskGroup::Run);
        let is_default = is_group && one.is_main && !have_default.contains(&one.group) && (one.group != TaskGroup::Run || programs == 1);
        if is_default {
            have_default.push(one.group.clone());
        }
        let before = |name: &str| found.iter().position(|other| other.name == name && other.of == one.of && other.folder == one.folder);
        tasks.push(HexTask {
            name: named[at].clone(),
            command: one.call.plain_line(cfg!(windows)),
            folder: relative(&one.folder, &summary.root),
            group: one.group.clone(),
            is_default,
            depends_on: one.after.and_then(before).map(|at| named[at].clone()).unwrap_or_default(),
            terminal: TaskTerminal::Panel,
            root: summary.root.clone(),
        });
    }
    tasks
}

fn watch() -> TaskGroup {
    TaskGroup::Custom("watch".to_owned())
}

fn of_cargo(summary: &ProjectSummary, programs: &Programs<'_>, found: &mut Vec<Found>) {
    for path in summary.cargo_manifests.iter().filter(|path| is_outermost(path, &summary.cargo_manifests)) {
        let (Some(manifest), Some(folder)) = (Manifest::read(path), path.parent()) else { continue };
        // A package that is a workspace as well otherwise only means itself.
        let all: &[&str] = if manifest.is_workspace && manifest.package.is_some() { &["--workspace"] } else { &[] };
        for (command, group) in [("build", TaskGroup::Build), ("test", TaskGroup::Test)] {
            found.push(Found::new(command, group, ProjectKind::Cargo, folder, call("cargo", &[&[command], all].concat())));
        }
        if (programs.is_there)("cargo-watch") {
            let what = if manifest.default_program.is_some() { "run" } else { "test" };
            found.push(Found::new("watch", watch(), ProjectKind::Cargo, folder, call("cargo", &["watch", "-x", what])));
        }
    }
}

fn of_dotnet(summary: &ProjectSummary, found: &mut Vec<Found>) {
    let folder_of = |path: &Path| path.parent().unwrap_or(&summary.root).to_path_buf();
    let file_of = |path: &Path| path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let of = |does: Does| summary.debug_targets.iter().filter(move |target| target.kind == ProjectKind::DotNet && target.does == does);
    // The solution has all of them. Without one each project is there for itself.
    if let Some(solution) = &summary.selected_solution {
        found.push(Found::new("build", TaskGroup::Build, ProjectKind::DotNet, &folder_of(solution), call("dotnet", &["build", &file_of(solution)])));
        if of(Does::Test).next().is_some() {
            found.push(Found::new("test", TaskGroup::Test, ProjectKind::DotNet, &folder_of(solution), call("dotnet", &["test", &file_of(solution)])));
        }
    } else {
        for project in &summary.dotnet_projects {
            found.push(Found::new("build", TaskGroup::Build, ProjectKind::DotNet, &folder_of(project), call("dotnet", &["build", &file_of(project)])));
        }
        for tests in of(Does::Test) {
            let project = &tests.manifest_path;
            found.push(Found::new("test", TaskGroup::Test, ProjectKind::DotNet, &folder_of(project), call("dotnet", &["test", &file_of(project)])));
        }
    }
    for program in of(Does::Run).filter(|program| program.is_default) {
        let project = &program.manifest_path;
        found.push(Found::new("watch", watch(), ProjectKind::DotNet, &folder_of(project), call("dotnet", &["watch", "--project", &file_of(project)])));
    }
}

fn of_cmake(summary: &ProjectSummary, found: &mut Vec<Found>) {
    let has_tests = summary.cmake_lists.iter().any(|path| std::fs::read_to_string(path).is_ok_and(|text| ["add_test", "discover_tests", "gtest_add_tests"].iter().any(|word| text.contains(word))));
    for path in summary.cmake_lists.iter().filter(|path| is_outermost(path, &summary.cmake_lists)) {
        let Some(folder) = path.parent() else { continue };
        let first = Preparation::of(folder, false);
        let into = relative(&crate::testing::native::cmake_folder(folder).unwrap_or_else(|| first.into.clone()), folder);
        let mut configure = first.arguments(&into);
        configure.push("-DCMAKE_EXPORT_COMPILE_COMMANDS=ON".to_owned());
        let mut all = vec![
            ("configure", TaskGroup::Custom(String::new()), None, ProgramCall { program: "cmake".to_owned(), arguments: configure }),
            ("build", TaskGroup::Build, Some("configure"), call("cmake", &["--build", &into, "--config", "Debug"])),
        ];
        if has_tests {
            all.push(("test", TaskGroup::Test, Some("build"), call("ctest", &["--test-dir", &into, "-C", "Debug", "--output-on-failure"])));
        }
        for (name, group, after, call) in all {
            found.push(Found { after, ..Found::new(name, group, ProjectKind::CMake, folder, call) });
        }
    }
}

fn of_go(summary: &ProjectSummary, found: &mut Vec<Found>) {
    for path in summary.go_modules.iter().filter(|path| path.file_name().is_some_and(|name| name == "go.mod")) {
        let Some(folder) = path.parent() else { continue };
        for (command, group) in [("build", TaskGroup::Build), ("test", TaskGroup::Test)] {
            found.push(Found::new(command, group, ProjectKind::Go, folder, call("go", &[command, "./..."])));
        }
    }
}

fn of_dub(summary: &ProjectSummary, found: &mut Vec<Found>) {
    for folder in summary.dub_files.iter().filter_map(|path| path.parent()) {
        for (command, group) in [("build", TaskGroup::Build), ("test", TaskGroup::Test)] {
            found.push(Found::new(command, group, ProjectKind::Dub, folder, call("dub", &[command])));
        }
    }
}

fn of_python(summary: &ProjectSummary, programs: &Programs<'_>, found: &mut Vec<Found>) {
    let mut folders: Vec<&Path> = summary.python_configs.iter().filter_map(|path| path.parent()).collect();
    folders.dedup();
    for folder in &folders {
        let python = (programs.python)(folder);
        let is_of_it = |test: &PathBuf| test.ancestors().skip(1).find(|above| folders.contains(above)) == Some(*folder);
        if summary.python_tests.iter().any(is_of_it) {
            let stack = summary.debug_targets.iter().find(|target| target.kind == ProjectKind::Python && target.working_directory == *folder).and_then(|target| stacks::stack(target.stack.as_deref()?));
            let of_stack = stack.filter(|stack| !stack.test.is_empty()).and_then(|stack| Some(of_words(stack.fill(&stack.test, Some(&stack.begin(folder)?), &python))));
            found.push(Found::new("test", TaskGroup::Test, ProjectKind::Python, folder, of_stack.unwrap_or_else(|| tests_of_python(folder, &python))));
        }
        if folder.join("requirements.txt").is_file() {
            let install = call(&python, &["-m", "pip", "install", "-r", "requirements.txt"]);
            found.push(Found::new("install", TaskGroup::Custom(String::new()), ProjectKind::Python, folder, install));
        }
    }
}

fn of_java(summary: &ProjectSummary, found: &mut Vec<Found>) {
    for path in summary.java_projects.iter().filter(|path| is_outermost(path, &summary.java_projects)) {
        let Some(folder) = path.parent() else { continue };
        for (name, does, group) in [("build", if is_maven(path) { "package" } else { "build" }, TaskGroup::Build), ("test", "test", TaskGroup::Test)] {
            found.push(Found::new(name, group, ProjectKind::Java, folder, of_java_tool(path, does)));
        }
    }
}

/// What the stacks of the projects add, such as the migrations of a database.
fn of_stacks(summary: &ProjectSummary, programs: &Programs<'_>, found: &mut Vec<Found>) {
    let mut python: Vec<&PathBuf> = summary.python_configs.iter().collect();
    python.dedup_by_key(|path| path.parent());
    let projects = python.into_iter().map(|path| (ProjectKind::Python, path)).chain(summary.dotnet_projects.iter().map(|path| (ProjectKind::DotNet, path)));
    for (kind, manifest) in projects {
        let Some(folder) = manifest.parent() else { continue };
        let all = stacks::of_manifest(kind, manifest);
        for stack in all.main.iter().chain(&all.beside).filter(|stack| !stack.tasks.is_empty()) {
            let begin = if stack.begins.is_some() { stack.begin(folder) } else { Some(Begin::of_manifest(manifest)) };
            let Some(begin) = begin else { continue };
            let python = (programs.python)(folder);
            found.extend(stack.tasks.iter().map(|task| {
                let call = of_words(stack.fill(&task.command, Some(&begin), &python));
                Found::new(&task.name, TaskGroup::Custom(String::new()), kind, folder, call)
            }));
        }
    }
}

/// The commands of files that belong to no project, in the folder itself and in those of its projects. They name what they are of,
/// as `up` alone says nothing.
fn of_files(summary: &ProjectSummary, found: &mut Vec<Found>) {
    let mut folders = vec![summary.root.as_path()];
    folders.extend(summary.debug_targets.iter().map(|target| target.working_directory.as_path()));
    let mut seen = HashSet::new();
    folders.retain(|folder| seen.insert(*folder));
    for folder in folders {
        for (of, file) in stacks::table().files.iter().filter_map(|of| Some((of, of.find(folder)?))) {
            for task in &of.tasks {
                let call = of_words(task.command.iter().map(|word| word.replace("{file}", file)).collect());
                let name = format!("{} {}", of.name, task.name);
                found.push(Found { name, group: TaskGroup::Custom(String::new()), of: &of.name, folder: folder.to_path_buf(), call, after: None, is_main: false });
            }
        }
    }
}

/// The scripts of each `package.json`, and what installs its packages.
fn of_node(summary: &ProjectSummary, found: &mut Vec<Found>) {
    for folder in summary.node_packages.iter().filter_map(|path| path.parent()) {
        let Some(about) = node::package(folder) else { continue };
        let manager = node::manager(folder);
        let start = match built::node_start(folder) {
            Some(NodeStart::Script { name, .. }) => Some(name),
            _ => None,
        };
        let scripts = about.get("scripts").and_then(serde_json::Value::as_object);
        for name in scripts.into_iter().flatten().map(|(name, _)| name.as_str()) {
            let Some(command) = node::script(&about, name) else { continue };
            if is_hook(name, &about) || command.contains("no test specified") {
                continue;
            }
            let group = match name {
                "build" => TaskGroup::Build,
                "test" => TaskGroup::Test,
                _ if start == Some(name) || built::START_SCRIPTS.contains(&name) => TaskGroup::Run,
                _ if name.contains("watch") => watch(),
                _ => TaskGroup::Custom(String::new()),
            };
            let is_main = group != TaskGroup::Run || start == Some(name);
            found.push(Found { is_main, ..Found::new(name, group, ProjectKind::NodeTypeScript, folder, call(manager, &["run", name])) });
        }
        if about.get("dependencies").is_some() || about.get("devDependencies").is_some() {
            found.push(Found::new("install", TaskGroup::Custom(String::new()), ProjectKind::NodeTypeScript, folder, call(manager, &["install"])));
        }
    }
}

/// Whether the package manager runs a script by itself, before or after something else.
fn is_hook(name: &str, about: &serde_json::Value) -> bool {
    const HOOKS: [&str; 9] = ["prepare", "preinstall", "install", "postinstall", "prepublish", "prepublishOnly", "prepack", "postpack", "dependencies"];
    let goes_with = ["pre", "post"].iter().filter_map(|word| name.strip_prefix(word)).any(|other| node::script(about, other).is_some());
    HOOKS.contains(&name) || goes_with
}

/// The text of a `tasks.hor` with these tasks.
#[must_use]
pub fn tasks_file(tasks: &[HexTask]) -> String {
    let mut out = String::from(
        "// Tasks of this folder. Each task runs a command in a terminal tab. Start one with Run > Run Task.\n// Ctrl+Shift+B runs the default task of the group build, Run Without Debugging the default task of the group run.\n// A task runs after the task in depends_on and is skipped if that fails.\n\nlet tasks = {\n",
    );
    if tasks.is_empty() {
        out.push_str("    // hello: {\n    //     command: \"echo hello\",\n    //     folder: \".\",\n    //     group: \"build\",\n    //     default: true,\n    // },\n");
    }
    let quoted = |text: &str| format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""));
    let is_name = |text: &str| text.starts_with(|c: char| c.is_ascii_alphabetic()) && text.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    for task in tasks {
        let name = if is_name(&task.name) { task.name.clone() } else { quoted(&task.name) };
        out.push_str(&format!("    {name}: {{\n        command: {},\n", quoted(&task.command)));
        if !matches!(task.folder.as_str(), "" | ".") {
            out.push_str(&format!("        folder: {},\n", quoted(&task.folder)));
        }
        if !task.group.as_str().is_empty() {
            out.push_str(&format!("        group: {},\n", quoted(task.group.as_str())));
        }
        if task.is_default {
            out.push_str("        default: true,\n");
        }
        if !task.depends_on.is_empty() {
            out.push_str(&format!("        depends_on: {},\n", quoted(&task.depends_on)));
        }
        out.push_str("    },\n");
    }
    out.push_str("};\n");
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::targets::tests::{found_in, write};
    use crate::tools::{TaskManager, parse_tasks_hor};

    fn commands(root: &Path) -> Vec<HexTask> {
        detected(&found_in(root), &Programs { python: &|_| "python".to_owned(), hidl: vec!["hidl".to_owned()], is_there: &|_| false })
    }

    /// `name: command in folder`, with a star for the default one of a group.
    fn said(root: &Path) -> Vec<String> {
        let line = |task: HexTask| format!("{}{}: {} in {}", task.name, if task.is_default { "*" } else { "" }, task.command, task.folder);
        let mut all: Vec<String> = commands(root).into_iter().map(line).collect();
        all.sort();
        all
    }

    #[test]
    fn docker_has_its_commands_where_its_files_are() {
        let folder = tempfile::tempdir().expect("a folder");
        let root = folder.path();
        write(root, "compose.yaml", "services: {}\n");
        write(root, "docker-compose.yml", "services: {}\n");
        write(root, "api/go.mod", "module api\n");
        write(root, "api/main.go", "package main\n");
        write(root, "api/Dockerfile", "FROM scratch\n");
        let all = said(root);
        let docker: Vec<&str> = all.iter().filter(|one| one.contains("docker")).map(String::as_str).collect();
        assert_eq!(
            docker,
            [
                "Docker Compose down: docker compose down in .",
                "Docker Compose logs: docker compose logs --follow in .",
                "Docker Compose up: docker compose up --build in .",
                "Docker image: docker build --file Dockerfile . in api",
            ]
        );
        assert!(all.contains(&"run*: go run . in api".to_owned()), "{all:?}");
    }

    #[test]
    fn a_stack_brings_its_own_commands() {
        let folder = tempfile::tempdir().expect("a folder");
        let root = folder.path();
        write(root, "manage.py", "os.environ.setdefault('DJANGO_SETTINGS_MODULE', 'shop.settings')\n");
        write(root, "requirements.txt", "Django==6.1\n");
        write(root, "cart/tests/test_cart.py", "from django.test import TestCase\n");
        assert_eq!(
            said(root),
            [
                "install: python -m pip install -r requirements.txt in .",
                "make migrations: python manage.py makemigrations in .",
                "migrate: python manage.py migrate in .",
                "run*: python manage.py runserver in .",
                "test*: python manage.py test in .",
            ]
        );
        let folder = tempfile::tempdir().expect("a folder");
        let root = folder.path();
        write(root, "pom.xml", "<project><parent><artifactId>spring-boot-starter-parent</artifactId></parent></project>");
        write(root, "mvnw", "");
        assert_eq!(said(root), ["build*: ./mvnw package in .", "run*: ./mvnw spring-boot:run in .", "test*: ./mvnw test in ."]);
        let folder = tempfile::tempdir().expect("a folder");
        let root = folder.path();
        write(root, "package.json", r#"{ "scripts": { "dev": "vite", "tauri": "tauri" }, "devDependencies": { "@tauri-apps/cli": "2" } }"#);
        assert!(said(root).contains(&"install: npm install in .".to_owned()), "{:?}", said(root));
        let start = built::node_start(root);
        assert_eq!(start, Some(NodeStart::Script { manager: "npm", name: "tauri", arguments: vec!["dev"] }));
    }

    /// `npm run build`, `npm test` and `npm start` were offered for each package, whatever it had.
    #[test]
    fn only_scripts_that_a_package_has_are_offered() {
        let folder = tempfile::tempdir().expect("a folder");
        let root = folder.path();
        write(root, "package.json", r#"{ "scripts": { "dev": "vite", "predev": "tsc", "lint": "eslint .", "test": "echo \"Error: no test specified\" && exit 1", "prepare": "husky" }, "devDependencies": { "vite": "7" } }"#);
        write(root, "pnpm-lock.yaml", "");
        assert_eq!(said(root), ["dev*: pnpm run dev in .", "install: pnpm install in .", "lint: pnpm run lint in ."]);
        write(root, "package.json", r#"{ "main": "server.js" }"#);
        write(root, "server.js", "");
        assert_eq!(said(root), ["run*: node server.js in ."]);
    }

    #[test]
    fn a_solution_is_built_as_one_and_only_its_programs_run() {
        let folder = tempfile::tempdir().expect("a folder");
        let root = folder.path();
        write(root, "Shop.slnx", "<Solution />");
        write(root, "Shop/Shop.csproj", "<Project Sdk=\"Microsoft.NET.Sdk.Web\"><PropertyGroup><TargetFramework>net10.0</TargetFramework></PropertyGroup></Project>");
        write(root, "Cart/Cart.csproj", "<Project Sdk=\"Microsoft.NET.Sdk\"></Project>");
        assert_eq!(said(root), ["build*: dotnet build Shop.slnx in .", "run*: dotnet run --project Shop.csproj in Shop", "watch: dotnet watch --project Shop.csproj in Shop"]);
        write(root, "Cart.Tests/Cart.Tests.csproj", "<Project Sdk=\"MSTest.Sdk/4.0.0\"></Project>");
        assert!(said(root).contains(&"test*: dotnet test Shop.slnx in .".to_owned()), "{:?}", said(root));
    }

    #[test]
    fn a_workspace_of_cargo_has_its_programs_by_name() {
        let folder = tempfile::tempdir().expect("a folder");
        let root = folder.path();
        write(root, "Cargo.toml", "[package]\nname = \"shop\"\n[workspace]\nmembers = [\"cart\"]\n");
        write(root, "src/main.rs", "fn main() {}");
        write(root, "src/bin/till.rs", "fn main() {}");
        write(root, "cart/Cargo.toml", "[package]\nname = \"cart\"\n");
        write(root, "cart/src/lib.rs", "");
        assert_eq!(said(root), ["build*: cargo build --workspace in .", "run shop: cargo run --bin shop in .", "run till: cargo run --bin till in .", "test*: cargo test --workspace in ."]);
    }

    #[test]
    fn two_projects_in_one_folder_have_commands_with_names_of_their_own() {
        let folder = tempfile::tempdir().expect("a folder");
        let root = folder.path();
        write(root, "go.mod", "module shop\n");
        write(root, "main.go", "package main\n\nfunc main() {}\n");
        write(root, "cmd/till/main.go", "package main\n\nfunc main() {}\n");
        write(root, "web/package.json", r#"{ "scripts": { "build": "vite build", "dev": "vite" } }"#);
        let name = root.file_name().expect("a name").to_string_lossy().into_owned();
        let wanted = [
            "build (web): npm run build in web".to_owned(),
            "build*: go build ./... in .".to_owned(),
            "dev: npm run dev in web".to_owned(),
            "run till: go run ./cmd/till in .".to_owned(),
            format!("run {name}: go run . in ."),
            "test*: go test ./... in .".to_owned(),
        ];
        let said = said(root);
        assert!(wanted.iter().all(|line| said.contains(line)) && said.len() == wanted.len(), "{said:?}");
    }

    #[test]
    fn python_and_cmake_have_tests_only_where_some_are() {
        let folder = tempfile::tempdir().expect("a folder");
        let root = folder.path();
        write(root, "py/requirements.txt", "fastapi\n");
        write(root, "py/main.py", "");
        write(root, "c/CMakeLists.txt", "add_executable(shop main.c)\n");
        write(root, "c/lib/CMakeLists.txt", "add_library(cart cart.c)\n");
        let first = said(root);
        assert!(first.contains(&"run*: python main.py in py".to_owned()) && !first.iter().any(|line| line.starts_with("test")), "{first:?}");
        assert_eq!(first.iter().filter(|line| line.starts_with("build")).count(), 1, "{first:?}");
        write(root, "py/tests/test_shop.py", "import unittest\n");
        write(root, "c/lib/CMakeLists.txt", "add_test(NAME cart COMMAND cart)\n");
        let then = commands(root);
        let of = |name: &str| then.iter().find(|task| task.name == name).unwrap_or_else(|| panic!("{name} in {then:?}"));
        assert_eq!((of("test").command.as_str(), of("test").depends_on.as_str()), ("ctest --test-dir build -C Debug --output-on-failure", "build"));
        assert_eq!(of("test (py)").command, "python -m unittest discover -s tests");
        assert_eq!(of("build").depends_on, "configure");
        write(root, "py/requirements.txt", "fastapi\npytest\n");
        assert!(commands(root).iter().any(|task| task.command == "python -m pytest"));
    }

    #[test]
    fn what_is_written_is_read_with_all_its_tasks() {
        let folder = tempfile::tempdir().expect("a folder");
        let root = folder.path();
        write(root, "a b/CMakeLists.txt", "add_test(NAME cart COMMAND cart)\n");
        write(root, "a b/package.json", r#"{ "scripts": { "build": "tsc", "test:unit": "vitest", "it's \"odd\"": "x" } }"#);
        write(root, "game/project.hor", "");
        let file = root.join("tasks.hor");
        for tasks in [commands(root), Vec::new()] {
            let text = tasks_file(&tasks);
            std::fs::write(&file, &text).expect("a file");
            crate::hidl_project::model::play_tests::is_in_order(&file);
            let read = parse_tasks_hor(&text, root).expect("a file that reads");
            assert_eq!(read, tasks, "{text}");
            for task in &read {
                TaskManager::new().resolve_chain(&read, task).expect("every task it waits for is there");
            }
        }
    }
}
