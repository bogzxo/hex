//! `build`: checks, builds or exports what lies in the project, each with the tools of its own language.

use std::path::{Path, PathBuf};
use std::time::Duration;

use horizon_agent::answer::{Lines, short};
use horizon_agent::{Cancel, Folders, Project as _, code, files};
use serde::Deserialize;
use serde_json::Value;

use super::desk::Desk;
use super::run::{Ran, Step};
use crate::app::HexApp;
use crate::bridge::{DiagnosticItem, Severity};
use crate::engine::publish;
use crate::testing::native::cmake_folder;
use crate::tools::cmake::Preparation;
use crate::testing::runners::hidl_program;
use crate::testing::java;
use crate::tools::output::{OutputChannelId, OutputStream};
use crate::tools::problems::{parse_hidl_json, read_build_problems};
use crate::tools::python::Pythons;
use crate::tools::{TaskGroup, node};

/// The longest that one program may take.
const LIMIT: Duration = Duration::from_secs(50 * 60);
/// How deep below an opened folder something to build is looked for.
const DEPTH: usize = 3;
/// More places than this are only built when one of them is asked for.
const MOST_PLACES: usize = 4;
const MOST_ERRORS: usize = 25;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
enum What {
    #[default]
    Check,
    Build,
    Export,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Asked {
    what: What,
    release: bool,
    path: Option<String>,
}

/// What something is built with. The first ones come first where a folder has several.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Kind {
    Hidl,
    Cargo,
    DotNet,
    Node,
    Go,
    CMake,
    Dub,
    Maven,
    Gradle,
    Python,
    Make,
}

/// Something that can be built.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Place {
    kind: Kind,
    folder: PathBuf,
    /// The file that says how.
    file: PathBuf,
}

fn place_of(file: &Path) -> Option<Place> {
    let name = file.file_name()?.to_string_lossy().to_lowercase();
    let kind = match name.as_str() {
        "project.hor" => Kind::Hidl,
        "cargo.toml" => Kind::Cargo,
        "package.json" => Kind::Node,
        "go.mod" => Kind::Go,
        "cmakelists.txt" => Kind::CMake,
        "dub.json" | "dub.sdl" => Kind::Dub,
        "pom.xml" => Kind::Maven,
        "build.gradle" | "build.gradle.kts" | "settings.gradle" | "settings.gradle.kts" => Kind::Gradle,
        "pyproject.toml" | "setup.py" | "mypy.ini" => Kind::Python,
        "makefile" => Kind::Make,
        name if [".sln", ".slnx", ".csproj", ".fsproj"].iter().any(|ending| name.ends_with(ending)) => Kind::DotNet,
        _ => return None,
    };
    Some(Place { kind, folder: file.parent()?.to_path_buf(), file: file.to_path_buf() })
}

/// The places among some files, without those that are part of another one.
fn outermost(files: impl IntoIterator<Item = PathBuf>) -> Vec<Place> {
    let mut found: Vec<Place> = files.into_iter().filter_map(|file| place_of(&file)).collect();
    // A solution comes before the projects beside it.
    let is_part = |file: &Path| file.extension().is_some_and(|ending| ending.to_string_lossy().to_lowercase().ends_with("proj"));
    found.sort_by_key(|place| (place.folder.components().count(), place.kind, is_part(&place.file), place.file.clone()));
    let mut kept: Vec<Place> = Vec::new();
    for place in found {
        let is_covered = kept.iter().any(|other| match place.kind {
            // A makefile beside something else only wraps it.
            Kind::Make => place.folder.starts_with(&other.folder),
            kind => other.kind == kind && place.folder.starts_with(&other.folder),
        });
        if !is_covered {
            kept.push(place);
        }
    }
    kept
}

/// What to build for a file or folder that was named: the nearest that is at it or above it.
fn at_or_above(path: &Path, folders: &Folders) -> Vec<Place> {
    let start = if path.is_dir() { Some(path) } else { path.parent() };
    for folder in start.into_iter().flat_map(Path::ancestors).take_while(|folder| folders.contain(folder)) {
        let beside = std::fs::read_dir(folder).into_iter().flatten().flatten().map(|entry| entry.path()).filter(|path| path.is_file());
        let found = outermost(beside);
        if !found.is_empty() {
            return found;
        }
    }
    Vec::new()
}

/// The programs that do it, one after the other, or why there is none.
fn steps(place: &Place, what: What, release: bool, pythons: &Pythons) -> Result<Vec<Step>, String> {
    let folder = place.folder.as_path();
    let file = place.file.to_string_lossy();
    let step = |program: &str, args: &[&str]| Step::new(folder, program, args);
    let check = what == What::Check;
    Ok(match place.kind {
        Kind::Hidl if check => vec![step(&hidl_program(), &["check", "--message-format", "json", &file])],
        Kind::Hidl => {
            let name = folder.file_name().map_or_else(|| "app".to_owned(), |name| name.to_string_lossy().into_owned());
            let output = folder.join("dist").join(name);
            vec![step(&hidl_program(), &["build", &file, "-o", &output.to_string_lossy()])]
        }
        Kind::Cargo => {
            let command = if check { step("cargo", &["check", "--all-targets"]) } else { step("cargo", &["build"]) };
            vec![if release { command.with(&["--release"]) } else { command }.with(&["--message-format", "json"])]
        }
        Kind::DotNet => {
            let how = if release { "Release" } else { "Debug" };
            vec![step("dotnet", &["build", &file, "--nologo", "-v", "q", "-clp:NoSummary", "-c", how])]
        }
        Kind::Node => {
            let about = node::package(folder).ok_or_else(|| format!("{file} can't be read as JSON."))?;
            if !check {
                node::script(&about, "build").ok_or_else(|| format!("{file} has no script named build."))?;
                return Ok(vec![step(node::manager(folder), &["run", "build"])]);
            }
            let node_runs = |program: &Path, args: &[&str]| step("node", &[&program.to_string_lossy()]).with(args);
            let mut all = Vec::new();
            if folder.join("tsconfig.json").is_file()
                && let Some(tsc) = node::program(folder, "typescript")
            {
                all.push(node_runs(&tsc, &["--noEmit", "--pretty", "false", "-p", "tsconfig.json"]));
            }
            if let Some(svelte) = node::program(folder, "svelte-check") {
                all.push(node_runs(&svelte, &["--output", "machine"]));
            }
            if all.is_empty() {
                let script = ["check", "typecheck", "lint"].into_iter().find(|name| node::script(&about, name).is_some());
                let script = script.ok_or("Nothing here checks JavaScript as a whole. `problems` has what the language server says, and the scripts of package.json are run in the terminal.")?;
                all.push(step(node::manager(folder), &["run", script]));
            }
            all
        }
        Kind::Go if check => vec![step("go", &["vet", "./..."])],
        Kind::Go => vec![step("go", &["build", "./..."])],
        Kind::CMake => {
            let how = if release { "Release" } else { "Debug" };
            let made = cmake_folder(folder);
            let first = Preparation::of(folder, release);
            let into = made.as_ref().unwrap_or(&first.into).to_string_lossy();
            let build = step("cmake", &["--build", &into, "--config", how]);
            match made {
                Some(_) => vec![build],
                None => {
                    let words = first.arguments(&into);
                    vec![step("cmake", &words.iter().map(String::as_str).collect::<Vec<_>>()), build]
                }
            }
        }
        Kind::Dub => {
            let how = if check { "syntax" } else if release { "release" } else { "debug" };
            vec![step("dub", &["build", &format!("--build={how}")])]
        }
        Kind::Maven => {
            let goal = if check { "test-compile" } else { "package" };
            vec![step(&java::tool(folder, "mvnw", "mvn"), &["-q", "-B", goal]).with(if check { &[] } else { &["-DskipTests"] })]
        }
        Kind::Gradle => {
            let goal = if check { "testClasses" } else { "assemble" };
            vec![step(&java::tool(folder, "gradlew", "gradle"), &[goal, "--console=plain", "-q"])]
        }
        Kind::Python => {
            let python = pythons.for_place(folder).path().ok_or("Python isn't installed here.")?.to_string_lossy().into_owned();
            let about = std::fs::read_to_string(folder.join("pyproject.toml")).unwrap_or_default();
            if !check {
                if !about.contains("[build-system]") {
                    return Err("There is nothing to build in Python here. check looks for mistakes, and run_tests runs its tests.".to_owned());
                }
                return Ok(vec![step(&python, &["-m", "build"])]);
            }
            let mut all = Vec::new();
            if about.contains("[tool.mypy]") || folder.join("mypy.ini").is_file() {
                all.push(step(&python, &["-m", "mypy", ".", "--no-color-output", "--no-error-summary", "--show-column-numbers"]));
            }
            if about.contains("[tool.ruff") || folder.join("ruff.toml").is_file() {
                all.push(step(&python, &["-m", "ruff", "check", ".", "--output-format", "concise"]));
            }
            if all.is_empty() {
                return Err("This project names no checker for Python. `problems` has what the language server says.".to_owned());
            }
            all
        }
        Kind::Make => vec![step("make", if check { &["--dry-run"] } else { &[] })],
    })
}

/// What a program said, with the messages of Cargo as somebody reads them.
struct Read {
    text: String,
    problems: Vec<DiagnosticItem>,
    /// What stands in the answer for each error, the whole message where the program writes one.
    errors: Vec<String>,
    warnings: usize,
}

fn read(place: &Place, ran: &Ran, folders: &Folders) -> Read {
    let shown = |it: &DiagnosticItem| {
        let code = if it.column > 0 { format!(":{}", it.column + 1) } else { String::new() };
        format!("{}:{}{code}: {}", folders.show(&it.path), it.line + 1, short(&it.message.replace('\n', " "), 400))
    };
    let base = place.folder.as_path();
    let mut said = Vec::new();
    let mut whole = Vec::new();
    let mut warnings = 0;
    for line in &ran.lines {
        let message = line.starts_with('{').then(|| serde_json::from_str::<Value>(line).ok()).flatten();
        let Some(message) = message.filter(|_| place.kind == Kind::Cargo) else {
            said.push(line.clone());
            continue;
        };
        let message = &message["message"];
        let (Some(text), Some(level)) = (message["rendered"].as_str(), message["level"].as_str()) else { continue };
        said.extend(text.lines().map(str::to_owned));
        let has_place = message["spans"].as_array().is_some_and(|spans| !spans.is_empty());
        match level {
            // The last ones only count the others.
            "error" if has_place => whole.push(text.trim_end().to_owned()),
            "warning" if has_place => warnings += 1,
            _ => {}
        }
    }
    let text = said.join("\n");
    let problems: Vec<DiagnosticItem> = if place.kind == Kind::Hidl {
        let read = parse_hidl_json(&text).into_iter().map(|it| DiagnosticItem {
            path: base.join(&it.file),
            line: it.line,
            column: it.column,
            length: 0,
            message: format!("{} ({}){}", it.message, it.code, it.help.map(|help| format!(". {help}")).unwrap_or_default()),
            severity: it.severity,
            source: String::new(),
        });
        read.collect()
    } else {
        read_build_problems(&text, ran.exit, Some(&place.file), Some(base))
    };
    if place.kind != Kind::Cargo {
        warnings = problems.iter().filter(|it| it.severity == Severity::Warning).count();
        whole = problems.iter().filter(|it| it.severity == Severity::Error).map(shown).collect();
    }
    whole.dedup();
    Read { text, problems, errors: whole, warnings }
}

/// The answer for one program.
fn told(step: &Step, ran: &Ran, read: &Read) -> String {
    let count = |number: usize, one: &str| if number == 1 { format!("1 {one}") } else { format!("{number} {one}s") };
    let ended = if ran.exit == 0 { "is done".to_owned() } else { format!("failed with {}", ran.exit) };
    let mut lines = Lines::new(MOST_ERRORS);
    lines.note(&format!(
        "{} {ended} after {:.1} s: {}, {}.",
        step.shown(),
        ran.took.as_secs_f32(),
        count(read.errors.len(), "error"),
        count(read.warnings, "warning")
    ));
    for error in &read.errors {
        let part: Vec<&str> = error.lines().take(16).collect();
        lines.push(&part.join("\n"));
    }
    if ran.exit != 0 && read.errors.is_empty() {
        lines.note("It named no place. The end of what it said:");
        let kept: Vec<&str> = read.text.lines().filter(|line| !line.trim().is_empty()).collect();
        for line in &kept[kept.len().saturating_sub(40)..] {
            lines.note(&short(line, 300));
        }
    }
    lines.finish("Repair these first, the others may go with them.")
}

/// Makes the folder of a game that a player gets, in the same way as Publish does it.
fn export(place: &Place, release: bool, cancel: &Cancel) -> Result<String, String> {
    let mut options = publish::Options::for_project(&place.folder);
    options.scene = publish::entry_scene(&place.folder);
    if options.scene.is_none() {
        return Err("This project has no scene, so it is a program and not a game. build makes one file of it.".to_owned());
    }
    options.cancel = Some(cancel.flag());
    if release {
        options.tier = publish::Tier::AotImage;
    }
    let mut log = Vec::new();
    let result = publish::publish(&options, &mut |event| {
        if let publish::Event::Log(line) = event {
            log.push(line);
        }
    });
    match result {
        Ok(report) => {
            let megabytes = report.bytes as f64 / 1_048_576.0;
            Ok(format!("The game is in {}, {megabytes:.1} MB, after {:.1} s.", report.output.display(), report.millis as f64 / 1_000.0))
        }
        Err(why) => {
            let last = log[log.len().saturating_sub(20)..].join("\n");
            Err(format!("The game wasn't exported: {why}\n{last}"))
        }
    }
}

impl Desk {
    pub(super) fn build(&self, asked: Value, cancel: &Cancel) -> Result<String, String> {
        let asked: Asked = code::arguments(asked)?;
        let folders = self.folders();
        let places = match &asked.path {
            Some(path) => at_or_above(&folders.resolve(path)?, &folders),
            None => outermost(folders.all().iter().flat_map(|root| files::below_to(root, Some(DEPTH)))),
        };
        if places.is_empty() {
            return Err("There is nothing to build here. `problems` has what the language servers say.".to_owned());
        }
        if places.len() > MOST_PLACES {
            let names: Vec<String> = places.iter().map(|place| folders.show(&place.file)).collect();
            return Err(format!("There are {} things to build. Give path with one of them: {}", names.len(), short(&names.join(", "), 1_500)));
        }
        if asked.what == What::Export {
            let game = places.iter().find(|place| place.kind == Kind::Hidl).ok_or("Only a game of Horizon is exported. build with release makes the others.")?;
            return export(game, asked.release, cancel);
        }
        // What the last build said is over with this one.
        self.host.in_window(|hex| hex.tools.clear_build_problems())?;
        let pythons = self.host.in_window(|hex| hex.tools.pythons())?;
        let mut told_all = Vec::new();
        if asked.what == What::Build
            && asked.path.is_none()
            && let Some(task) = self.own_task()?
        {
            told_all.push(self.run_step(&places[0], &task, cancel)?.0);
            return Ok(self.with_unsaved(told_all));
        }
        for place in &places {
            let all = match steps(place, asked.what, asked.release, &pythons) {
                Ok(all) => all,
                // One of several that has nothing to do is no reason to leave out the others.
                Err(why) if places.len() > 1 => {
                    told_all.push(format!("{}: {why}", folders.show(&place.file)));
                    continue;
                }
                Err(why) => return Err(why),
            };
            for step in all {
                let (told, went_well) = self.run_step(place, &step, cancel)?;
                told_all.push(told);
                if !went_well {
                    break;
                }
            }
        }
        Ok(self.with_unsaved(told_all))
    }

    /// The task that the project itself calls its build.
    fn own_task(&self) -> Result<Option<Step>, String> {
        let plan = self.host.in_window(|hex| hex.tools.plan_default_task(&TaskGroup::Build, None, cfg!(windows)))??;
        Ok(plan.map(|plan| {
            if cfg!(windows) {
                Step::new(&plan.working_folder, "powershell", &["-NoProfile", "-NonInteractive", "-Command", &plan.command_line])
            } else {
                Step::new(&plan.working_folder, "sh", &["-c", &plan.command_line])
            }
        }))
    }

    /// Runs one program, and shows the person what it said and what is wrong. Tells whether it went well.
    fn run_step(&self, place: &Place, step: &Step, cancel: &Cancel) -> Result<(String, bool), String> {
        let ran = step.run(LIMIT, cancel)?;
        let read = read(place, &ran, &self.folders());
        let told = told(step, &ran, &read);
        let headline = format!("> {}", step.shown());
        let (text, problems, failed) = (read.text, read.problems, ran.exit != 0);
        self.host.in_window(move |hex| hex.agent_built(&headline, &text, problems, failed))?;
        Ok((told, !failed))
    }

    /// The programs read what is on the disk.
    pub(super) fn with_unsaved(&self, mut told: Vec<String>) -> String {
        let folders = self.folders();
        let unsaved: Vec<String> = self.unsaved().iter().map(|path| folders.show(path)).collect();
        if !unsaved.is_empty() {
            told.push(format!("The person has changes in {} that aren't saved, and they weren't in this.", unsaved.join(", ")));
        }
        told.join("\n\n")
    }
}

impl HexApp {
    /// Something was built for an agent. The person sees it as if they had built it.
    fn agent_built(&mut self, headline: &str, text: &str, problems: Vec<DiagnosticItem>, failed: bool) {
        let output = &mut self.tools.output;
        output.append_line(OutputChannelId::Build, headline, OutputStream::System, false);
        output.append(OutputChannelId::Build, text, OutputStream::Stdout, failed);
        self.tools.add_build_problems(problems);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(root: &Path, file: &str, text: &str) -> PathBuf {
        let path = root.join(file);
        std::fs::create_dir_all(path.parent().expect("a parent")).expect("a folder");
        std::fs::write(&path, text).expect("written");
        path
    }

    #[test]
    fn a_part_of_something_is_not_built_by_itself() {
        let files = ["Cargo.toml", "crates/a/Cargo.toml", "Makefile", "web/package.json", "tools/Shop.sln", "tools/Shop.csproj", "tools/shop/Shop.Tests.csproj", "game/project.hor"];
        let found = outermost(files.map(PathBuf::from));
        let names: Vec<String> = found.iter().map(|place| place.file.to_string_lossy().replace('\\', "/")).collect();
        assert_eq!(names, ["Cargo.toml", "game/project.hor", "tools/Shop.sln", "web/package.json"]);
        assert_eq!(outermost([PathBuf::from("Makefile")]).len(), 1);
    }

    #[test]
    fn a_file_that_is_named_leads_to_what_it_belongs_to() {
        let root = tempfile::tempdir().expect("a folder");
        let root = horizon_agent::place::real(root.path()).expect("it is there");
        write(&root, "Cargo.toml", "[workspace]");
        write(&root, "crates/a/Cargo.toml", "[package]");
        let source = write(&root, "crates/a/src/lib.rs", "");
        let folders = Folders::new([root.clone()]);
        assert_eq!(at_or_above(&source, &folders)[0].folder, root.join("crates/a"));
        assert_eq!(at_or_above(&root.join("crates"), &folders)[0].folder, root);
    }

    #[test]
    fn each_language_is_built_with_its_own_tools() {
        let root = tempfile::tempdir().expect("a folder");
        let of = |file: &str, what, release| {
            let place = place_of(&root.path().join(file)).expect("a place");
            steps(&place, what, release, &Pythons::default()).map(|all| all.iter().map(Step::shown).collect::<Vec<_>>())
        };
        assert_eq!(of("Cargo.toml", What::Check, false).expect("steps"), ["cargo check --all-targets --message-format json"]);
        assert_eq!(of("Cargo.toml", What::Build, true).expect("steps"), ["cargo build --release --message-format json"]);
        assert_eq!(of("go.mod", What::Check, false).expect("steps"), ["go vet ./..."]);
        assert_eq!(of("dub.json", What::Build, true).expect("steps"), ["dub build --build=release"]);
        assert_eq!(of("pom.xml", What::Build, false).expect("steps"), ["mvn -q -B package -DskipTests"]);
        assert_eq!(of("build.gradle.kts", What::Check, false).expect("steps"), ["gradle testClasses --console=plain -q"]);
        // The first time CMake has to be asked for its files too.
        assert_eq!(of("CMakeLists.txt", What::Build, false).expect("steps").len(), 2);
        write(root.path(), "out/build/x64/CMakeCache.txt", "");
        assert_eq!(of("CMakeLists.txt", What::Build, false).expect("steps").len(), 1);

        write(root.path(), "package.json", r#"{ "scripts": { "build": "vite build" } }"#);
        assert_eq!(of("package.json", What::Build, false).expect("steps"), ["npm run build"]);
        assert!(of("package.json", What::Check, false).expect_err("nothing").contains("problems"));
        write(root.path(), "tsconfig.json", "{}");
        write(root.path(), "node_modules/typescript/package.json", r#"{ "bin": { "tsc": "./bin/tsc" } }"#);
        write(root.path(), "node_modules/typescript/bin/tsc", "");
        assert!(of("package.json", What::Check, false).expect("steps")[0].ends_with("--noEmit --pretty false -p tsconfig.json"));
    }

    #[test]
    fn an_answer_has_the_errors_and_no_more() {
        let folders = Folders::new([std::env::temp_dir()]);
        let place = Place { kind: Kind::Cargo, folder: std::env::temp_dir(), file: std::env::temp_dir().join("Cargo.toml") };
        let message = |level: &str, text: &str| {
            serde_json::json!({ "reason": "compiler-message", "message": { "level": level, "rendered": text, "spans": [{}] } }).to_string()
        };
        let lines = vec![
            "   Compiling shop v0.1.0".to_owned(),
            message("warning", "warning: unused variable: `a`\n --> src/lib.rs:1:5\n"),
            message("error", "error[E0308]: mismatched types\n --> src/lib.rs:2:5\n  |\n2 | \"a\"\n  | ^^^ expected `u32`, found `&str`\n"),
        ];
        let ran = Ran { exit: 101, lines, took: Duration::from_millis(1_500) };
        let read = read(&place, &ran, &folders);
        assert_eq!((read.errors.len(), read.warnings, read.problems.len()), (1, 1, 2));
        let step = Step::new(&place.folder, "cargo", &["check"]);
        let said = told(&step, &ran, &read);
        assert!(said.starts_with("cargo check failed with 101 after 1.5 s: 1 error, 1 warning.\nerror[E0308]"), "{said}");
        assert!(said.contains("expected `u32`") && !said.contains("unused variable"));

        let lost = Ran { exit: 1, lines: vec!["make: *** No rule to make target".to_owned()], took: Duration::ZERO };
        let place = Place { kind: Kind::Make, ..place };
        let read = super::read(&place, &lost, &folders);
        assert!(told(&step, &lost, &read).contains("No rule to make target"));
    }
}
