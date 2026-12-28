//! A HIDL program that isn't a game. `hidl build` makes one file of it that needs neither Hex nor HIDL, after the scripts are
//! checked and its tests have passed.

use std::collections::BTreeSet;
use std::fs;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::time::{Duration, Instant};

use super::reach::{self, Inventory, Kind, Manifest, project_value};
use super::{Event, Options, Readiness, Report, check_modules, hidl_command, log_lines, nameless, package, step, tell_checked};
use crate::hidl_project::values::Makes;
use crate::hidl_project::values::file::makes;
use crate::words::counted;

pub(crate) const STEPS: [&str; 3] = ["Check the scripts", "Run the tests", "Build the program"];
pub(crate) const TESTS: usize = 1;

const NO_HIDL: &str = "The module HIDL isn't on this computer, and it makes the program";
/// How long nobody notices that a run shall stop.
const LOOK_EVERY: Duration = Duration::from_millis(100);

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Program {
    /// The folder of its project, or one script that belongs to none.
    pub source: PathBuf,
    /// The function it begins with, if there is a project that names it.
    pub entry: Option<String>,
    /// Its tests run first, and nothing is made if one of them fails.
    pub tests: bool,
}

impl Program {
    /// The program of the project in this folder. None if it is a game or only code for others.
    pub fn of_project(root: &Path) -> Option<Self> {
        let text = fs::read_to_string(root.join("project.hor")).ok()?;
        let entry = project_value(&text, "entry");
        (makes(&text) == Makes::Program).then(|| Self { source: root.to_owned(), entry, tests: true })
    }

    /// The program that is this one file. None if it belongs to a project or is no script.
    pub fn of_script(file: &Path) -> Option<Self> {
        let is_script = reach::kind_of(&file.file_name()?.to_string_lossy()) == Kind::Script;
        let is_alone = !file.ancestors().skip(1).any(|folder| folder.join("project.hor").is_file());
        (is_script && is_alone && file.is_file()).then(|| Self { source: file.to_owned(), entry: None, tests: true })
    }

    /// The folder that the places in its files are written from.
    pub fn folder(&self) -> &Path {
        self.source.parent().filter(|_| self.source.is_file()).unwrap_or(&self.source)
    }

    fn inventory(&self, output: &Path) -> Result<Option<Inventory>, String> {
        if self.folder() != self.source {
            return Ok(None);
        }
        Inventory::scan(&self.source, &[output.to_owned()]).map(Some).map_err(|error| format!("{}: {error}", self.source.display()))
    }
}

/// How many scripts the program has, and which files they name. Those aren't part of it.
pub(super) fn preview(program: &Program, output: &Path) -> Result<Manifest, String> {
    let Some(inventory) = program.inventory(output)? else { return Ok(Manifest { scripts: 1, ..Manifest::default() }) };
    let scripts = inventory.files.iter().filter(|file| file.kind == Kind::Script).count();
    let named = reach::named_by_scripts(&program.source, &inventory);
    Ok(Manifest {
        scripts,
        stripped: named.len(),
        stripped_bytes: named.iter().map(|file| file.size).sum(),
        stripped_paths: named.iter().map(|file| file.path.clone()).collect::<BTreeSet<_>>().into_iter().collect(),
        ..Manifest::default()
    })
}

/// What the check says of its scripts before anything is made.
pub(super) fn analyse(program: &Program, hidl: &Path) -> Option<Readiness> {
    check_modules(hidl, program.folder(), &program.source, &[]).ok().map(|checked| checked.readiness)
}

/// Runs HIDL and gives each line to `tell` as it comes. The code it ends with, unless somebody stopped it.
fn run(exe: &Path, args: &[&str], cancel: Option<&AtomicBool>, tell: &mut dyn FnMut(String)) -> Result<Option<i32>, String> {
    let mut command = hidl_command(exe, args);
    // The runner that the program is made of is HIDL itself and never the window of Hex.
    command.env_remove("HIDL_RUNNER_STUB").stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = command.spawn().map_err(|error| format!("{} can't be started: {error}", exe.display()))?;
    let (send, lines) = channel();
    let streams: [Option<Box<dyn Read + Send>>; 2] =
        [child.stdout.take().map(|out| Box::new(out) as _), child.stderr.take().map(|err| Box::new(err) as _)];
    for stream in streams.into_iter().flatten() {
        let send = send.clone();
        std::thread::spawn(move || {
            let mut stream = BufReader::new(stream);
            let mut line = Vec::new();
            while stream.read_until(b'\n', &mut line).is_ok_and(|count| count > 0) {
                let said = String::from_utf8_lossy(&line).trim_end().to_owned();
                line.clear();
                if send.send(said).is_err() {
                    break;
                }
            }
        });
    }
    drop(send);
    loop {
        match lines.recv_timeout(LOOK_EVERY) {
            Ok(line) => tell(line),
            Err(RecvTimeoutError::Disconnected) => break,
            // What it started may live on and hold its output open.
            Err(RecvTimeoutError::Timeout) if child.try_wait().is_ok_and(|ended| ended.is_some()) => break,
            Err(RecvTimeoutError::Timeout) => {}
        }
        if cancel.is_some_and(|cancel| cancel.load(Ordering::Relaxed)) {
            let _ = child.kill();
            let _ = child.wait();
            return Err("Cancelled".to_owned());
        }
    }
    child.wait().map(|status| status.code()).map_err(|error| error.to_string())
}

/// Checks, tests and builds the program into `options.output`.
pub(super) fn publish(options: &Options, program: &Program, emit: &mut dyn FnMut(Event)) -> Result<Report, String> {
    let started = Instant::now();
    if let Some(why) = fs::read_to_string(options.root.join("project.hor")).ok().as_deref().and_then(nameless) {
        return Err(why);
    }
    let exe = options.hidl.as_deref().ok_or(NO_HIDL)?;
    let source = program.source.to_string_lossy();
    let cancel = options.cancel.as_deref();
    emit(Event::Log(format!("Publishing {} {} for {}", options.name, options.version, options.target.label())));

    step(options, emit, 0, |emit| tell_checked(check_modules(exe, program.folder(), &program.source, &[])?, emit).map(Some))?;

    step(options, emit, TESTS, |emit| {
        if !program.tests {
            return Ok(None);
        }
        let (mut tests, mut other) = (0, Vec::new());
        let code = run(exe, &["test", "--list", "--message-format=json", &source], cancel, &mut |line| {
            if line.starts_with('{') { tests += 1 } else if !line.is_empty() { other.push(line) }
        })?;
        if code != Some(0) {
            log_lines(emit, &other.join("\n"), super::MOST_DIAGNOSTICS);
            return Err(other.pop().unwrap_or_else(|| "The tests can't be read".to_owned()));
        }
        if tests == 0 {
            emit(Event::Log("There are no tests".to_owned()));
            return Ok(None);
        }
        let mut failed = Vec::new();
        let code = run(exe, &["test", &source], cancel, &mut |line| {
            failed.extend(line.strip_prefix("FAIL ").map(str::to_owned));
            emit(Event::Log(line));
        })?;
        match failed.first() {
            _ if code == Some(0) => Ok(Some(())),
            Some(first) => Err(format!("{} of {} failed. The first one is {first}", failed.len(), counted(tests, "test"))),
            None => Err("The tests didn't run to their end".to_owned()),
        }
    })?;

    let output = step(options, emit, 2, |emit| {
        fs::create_dir_all(&options.output).map_err(|error| format!("{}: {error}", options.output.display()))?;
        let product = options.product();
        let mut last = String::new();
        // How its scripts run stands in the project.
        let code = run(exe, &["build", &source, "-o", &product.to_string_lossy()], cancel, &mut |line| {
            if !line.is_empty() {
                last.clone_from(&line);
            }
            emit(Event::Log(line));
        })?;
        if code != Some(0) || !product.is_file() {
            return Err(if last.is_empty() { "HIDL made no program".to_owned() } else { last });
        }
        let sum = package::sum_of(&product).map_err(|error| format!("{}: {error}", product.display()))?;
        emit(Event::Log(format!("SHA-256 {sum}")));
        Ok(Some(product))
    })?
    .ok_or("No program")?;
    Ok(Report { bytes: super::dir_size(&output), output, millis: started.elapsed().as_millis() as u64 })
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::app::session_tests::built;
    use crate::engine::publish::Stage;

    const MAIN: &str = "namespace Greeter.Main;\n\nfunc greeting(): string => \"Good morning\";\n\nfunc main(): int {\n    \
                        print(greeting());\n    0\n}\n";

    fn folder(name: &str, tests: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("hex-publish-program-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("data")).expect("a folder");
        let project = "project {\n    name: \"Greeter\",\n    namespace: Greeter,\n    version: 1.2.0,\n    entry: Greeter.Main.main,\n}\n";
        fs::write(root.join("project.hor"), project).expect("the project");
        fs::write(root.join("main.hor"), format!("{MAIN}\n{tests}")).expect("a script");
        root
    }

    fn made(options: &Options) -> (Result<Report, String>, Vec<(usize, Stage)>, Vec<String>) {
        let (mut stages, mut lines) = (Vec::new(), Vec::new());
        let result = super::super::publish(options, &mut |event| match event {
            Event::Stage(at, stage) => stages.push((at, stage)),
            Event::Log(line) => lines.push(line),
            _ => {}
        });
        (result, stages, lines)
    }

    #[test]
    fn a_program_is_a_project_with_an_entry_or_a_script_of_its_own() {
        let root = folder("which", "");
        let program = Program::of_project(&root).expect("a program");
        assert_eq!((program.entry.as_deref(), program.folder()), (Some("Greeter.Main.main"), root.as_path()));
        assert_eq!(Program::of_script(&root.join("main.hor")), None, "the project is what is published");
        let options = Options::for_program(program);
        assert_eq!((options.name.as_str(), options.version.as_str()), ("Greeter", "1.2.0"));
        assert_eq!(options.product(), root.join("dist").join(if cfg!(windows) { "Greeter.exe" } else { "Greeter" }));

        let project = fs::read_to_string(root.join("project.hor")).expect("the project");
        for other in ["entry_scene: \"scenes/Main.scene.hor\"", "typing: checked"] {
            fs::write(root.join("project.hor"), project.replace("entry: Greeter.Main.main", other)).expect("another project");
            assert_eq!(Program::of_project(&root), None, "{other}");
        }
        fs::remove_file(root.join("project.hor")).expect("no project any more");
        let script = Program::of_script(&root.join("main.hor")).expect("a program");
        assert_eq!(script.folder(), root);
        assert_eq!(Options::for_program(script).name, "main");
        for (file, what) in [("Level.scene.hor", "scene 2d\n"), ("notes.txt", "text"), ("gone.hor", "")] {
            if !what.is_empty() {
                fs::write(root.join(file), what).expect("a file");
            }
            assert_eq!(Program::of_script(&root.join(file)), None, "{file}");
        }
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn the_files_that_its_scripts_name_are_no_part_of_it() {
        let root = folder("files", "func names(): string => fs.read_text(\"data/names.csv\");\n");
        for file in ["data/names.csv", "data/other.csv", "README.md"] {
            fs::write(root.join(file), "one,two\n").expect("a file");
        }
        let program = Program::of_project(&root).expect("a program");
        let contents = preview(&program, &root.join("dist")).expect("it can be read");
        assert_eq!((contents.scripts, contents.stripped, contents.stripped_bytes), (1, 1, 8));
        assert_eq!(contents.stripped_paths, ["data/names.csv"]);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn a_program_runs_alone_and_only_if_its_tests_pass() {
        let hidl = built("hidl");
        let root = folder("runs", "func test_greeting(): bool => greeting() == \"Good morning\";\n");
        let mut options = Options::for_program(Program::of_project(&root).expect("a program"));
        options.hidl = Some(hidl);
        let (result, stages, lines) = made(&options);
        let report = result.unwrap_or_else(|why| panic!("{why}\n{lines:?}"));
        assert!(matches!(stages[..], [(0, Stage::Running), (0, Stage::Passed(_)), (1, _), (1, Stage::Passed(_)), (2, _), (2, Stage::Passed(_))]), "{stages:?}");
        assert!(lines.iter().any(|line| line.starts_with("SHA-256 ")), "{lines:?}");
        // It is somewhere else, without its project.
        let alone = root.join("dist/alone").join(executable_name_of(&report.output));
        fs::create_dir_all(alone.parent().expect("a folder")).expect("a folder");
        fs::rename(&report.output, &alone).expect("the program");
        fs::remove_file(root.join("main.hor")).expect("no script any more");
        let said = std::process::Command::new(&alone).output().expect("it starts");
        assert_eq!(String::from_utf8_lossy(&said.stdout).trim(), "Good morning");

        fs::write(root.join("main.hor"), format!("{MAIN}\nfunc test_greeting(): bool => greeting() == \"Good night\";\n")).expect("a script");
        let (result, stages, _) = made(&options);
        let why = result.expect_err("a test fails");
        assert!(why.starts_with("Run the tests: 1 of 1 test failed. The first one is "), "{why}");
        assert!(matches!(stages.last(), Some((1, Stage::Failed))) && !report.output.exists(), "{stages:?}");

        if let Some(program) = &mut options.program {
            program.tests = false;
        }
        let (result, stages, lines) = made(&options);
        assert!(result.is_ok() && matches!(stages[3], (1, Stage::Skipped)), "{stages:?} {lines:?}");

        // Somebody who stops it waits for nothing.
        options.cancel = Some(Arc::new(AtomicBool::new(true)));
        assert_eq!(made(&options).0.expect_err("it was stopped"), "Cancelled");
        let _ = fs::remove_dir_all(root);
    }

    fn executable_name_of(path: &Path) -> &std::ffi::OsStr {
        path.file_name().expect("a name")
    }

    /// A test that never ends holds nobody up.
    #[test]
    fn a_run_ends_as_soon_as_somebody_stops_it() {
        let hidl = built("hidl");
        let root = folder("stops", "func test_forever(): bool {\n    while (true) {}\n    true\n}\n");
        let mut options = Options::for_program(Program::of_project(&root).expect("a program"));
        let stop = Arc::new(AtomicBool::new(false));
        (options.hidl, options.cancel) = (Some(hidl), Some(Arc::clone(&stop)));
        let result = super::super::publish(&options, &mut |event| {
            if matches!(event, Event::Stage(TESTS, Stage::Running)) {
                let stop = Arc::clone(&stop);
                std::thread::spawn(move || {
                    std::thread::sleep(Duration::from_secs(2));
                    stop.store(true, Ordering::Relaxed);
                });
            }
        });
        assert_eq!(result.expect_err("it was stopped"), "Run the tests: Cancelled");
        assert!(!options.product().exists());
        let _ = fs::remove_dir_all(root);
    }
}
