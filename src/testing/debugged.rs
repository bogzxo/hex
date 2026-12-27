//! What a debugger needs to run one test, in every language that has both here.
//!
//! Finding that out builds the test, so it never happens on the thread of the window. The debugger itself is found by its name
//! in the catalog, and may be missing.

use std::io::{BufRead as _, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::{Duration, Instant};

use horizon_tooling::LaunchOptions;
use serde_json::Value;

use super::model::{TestCase, TestKind, TestProject};
use super::runners::{find_python, hidl_program};
use super::{javascript, native};
use crate::tools::catalog::locate_on_path;
use crate::tools::debug::watch_harness;
use crate::tools::programs::{self, Started};

/// How long building the test may take.
const TO_BUILD: Duration = Duration::from_secs(30 * 60);
/// How long a built test program may take to say which tests it has.
const TO_LIST: Duration = Duration::from_secs(20);

/// A test that waits for its debugger.
pub enum Ready {
    /// A program and what it is given. The kind of the options is that of the debugger that is found.
    Program { adapter: &'static str, options: LaunchOptions },
    /// A process that does nothing until a debugger looks into it, by its number. The other one has started it.
    Waits { adapter: &'static str, process: u32, runner: Started },
    /// A test of HIDL as a program of its own.
    Script(Harness),
    /// A test of HIDL that plays in a scene, by the scene's path in the project.
    Scene { root: PathBuf, scene: String, test: String },
}

/// The lines of a HIDL test file, unchanged, with a `main` behind them that calls the test. What the debugger says of it belongs to
/// the file itself. It is deleted when this is dropped.
pub struct Harness {
    pub original: PathBuf,
    pub file: PathBuf,
    /// Of the original. What stands behind them is nobody's code.
    pub lines: u32,
    /// The line of the test, from 0.
    pub header: u32,
}

impl Harness {
    /// Writes it beside the file if that imports something, because imports are found from there, and else into a folder for files
    /// that nobody keeps.
    pub fn write(file: &Path, function: &str) -> Result<Self, String> {
        let source = std::fs::read_to_string(file).map_err(|why| format!("{} can't be read: {why}", file.display()))?;
        let text = watch_harness(&source, Some(function)).ok_or_else(|| format!("{} has no function {function}.", file.display()))?;
        let header = crate::tools::debug::hidl_test_functions(&source).into_iter().find(|(_, name)| *name == function).map_or(0, |(line, _)| line);
        let stem = file.file_stem().map(|stem| stem.to_string_lossy().replace('.', "-")).unwrap_or_default();
        let imports = source.lines().map(str::trim_start).any(|line| line.starts_with("import ") || line.starts_with("use "));
        // Two chats may debug the same file.
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let number = format!("{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed));
        let to = if imports {
            file.with_file_name(format!(".hex-debug-{stem}-{number}.hor"))
        } else {
            let folder = std::env::temp_dir().join("hex-debug");
            std::fs::create_dir_all(&folder).map_err(|why| why.to_string())?;
            folder.join(format!("{stem}-{number}.hor"))
        };
        std::fs::write(&to, text).map_err(|why| format!("{} can't be written: {why}", to.display()))?;
        Ok(Self { original: file.to_path_buf(), file: to, lines: source.lines().count() as u32, header })
    }
}

impl Drop for Harness {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.file);
    }
}

/// Builds the test and says how a debugger runs it. `stop` ends the build.
pub fn ready(project: &TestProject, test: &TestCase, stop: &dyn Fn() -> bool) -> Result<Ready, String> {
    match project.kind {
        TestKind::Hidl => hidl(project, test, stop),
        TestKind::Rust => rust(project, test, stop),
        TestKind::Python => python(project, test),
        TestKind::Dotnet => dotnet(project, test, stop),
        TestKind::CTest => ctest(project, test, stop),
        TestKind::JavaScript => javascript::debugged(project, test).map(|options| Ready::Program { adapter: "js-debug", options }),
        TestKind::Go => go(project, test),
        TestKind::Java => Err("Tests of Java can't be debugged in Hex yet. run_tests runs them.".to_owned()),
        TestKind::D => Err("dub builds all tests of a package into one program, so a single one can't be debugged. Debug the program instead.".to_owned()),
    }
}

/// Runs a program to its end and gives what it wrote, first what stood on the standard output.
fn said_by(folder: &Path, program: &str, args: &[&str], limit: Duration, stop: &dyn Fn() -> bool) -> Result<(bool, String, String), String> {
    let path = locate_on_path(program).ok_or_else(|| format!("{program} isn't installed here, or isn't on the PATH."))?;
    let mut command = horizon_tooling::process::hidden(path);
    command.args(args).current_dir(folder).env("NO_COLOR", "1").env("CARGO_TERM_COLOR", "never");
    let said = programs::ask_until(command, limit, stop).ok_or_else(|| if stop() { "Stopped.".to_owned() } else { format!("{program} didn't answer in time.") })?;
    Ok((said.ok, said.out, said.err))
}

/// The end of a text, for a build that failed.
fn end_of(text: &str) -> String {
    let lines: Vec<&str> = text.lines().filter(|line| !line.trim().is_empty()).collect();
    lines[lines.len().saturating_sub(30)..].join("\n")
}

fn options(program: impl Into<String>, args: Vec<String>, folder: &Path) -> LaunchOptions {
    let mut options = LaunchOptions::new(program, folder.to_string_lossy());
    options.arguments = args;
    options
}

// ---------------------------------------------------------------------------------------------

fn hidl(project: &TestProject, test: &TestCase, stop: &dyn Fn() -> bool) -> Result<Ready, String> {
    let file = test.file.as_deref().ok_or("The file of the test isn't known.")?;
    if test.scene.is_none() {
        return Harness::write(file, &test.name).map(Ready::Script);
    }
    let name = file.to_string_lossy();
    let args = ["test", "--list", "--message-format", "json", "--only", test.name.as_str(), &name];
    let (_, out, err) = said_by(&project.root, &hidl_program(), &args, TO_BUILD, stop)?;
    let scene = out.lines().filter_map(|line| serde_json::from_str::<Value>(line).ok()).find(|it| it["test"] == test.name.as_str());
    let scene = scene.and_then(|it| Some(it["scene"].as_str()?.to_owned()));
    let scene = scene.ok_or_else(|| format!("The scene of {} isn't found.\n{}{}", test.name, end_of(&out), end_of(&err)))?;
    Ok(Ready::Scene { root: project.root.clone(), scene, test: test.name.clone() })
}

// ---------------------------------------------------------------------------------------------

/// A test program that Cargo has built.
#[derive(Debug, PartialEq, Eq)]
struct Built {
    program: PathBuf,
    source: PathBuf,
    /// The folder of the package, which its tests run in.
    package: PathBuf,
}

/// The test programs among the messages of Cargo, and what its compiler complained about.
fn built_by_cargo(said: &str) -> (Vec<Built>, String) {
    let (mut built, mut errors) = (Vec::new(), String::new());
    for message in said.lines().filter(|line| line.starts_with('{')).filter_map(|line| serde_json::from_str::<Value>(line).ok()) {
        match message["reason"].as_str() {
            Some("compiler-artifact") if message["profile"]["test"] == true => {
                let path = |value: &Value| value.as_str().map(PathBuf::from);
                if let (Some(program), Some(source), Some(manifest)) = (path(&message["executable"]), path(&message["target"]["src_path"]), path(&message["manifest_path"])) {
                    built.push(Built { program, source, package: manifest.parent().unwrap_or(&manifest).to_path_buf() });
                }
            }
            Some("compiler-message") if message["message"]["level"] == "error" => errors.push_str(message["message"]["rendered"].as_str().unwrap_or_default()),
            _ => {}
        }
    }
    (built, errors)
}

fn rust(project: &TestProject, test: &TestCase, stop: &dyn Fn() -> bool) -> Result<Ready, String> {
    let manifest = project.manifest.to_string_lossy();
    let args = ["test", "--no-run", "--message-format", "json", "--manifest-path", &manifest];
    let (ok, out, err) = said_by(&project.root, "cargo", &args, TO_BUILD, stop)?;
    let (mut built, errors) = built_by_cargo(&out);
    if !ok {
        return Err(format!("The test doesn't build.\n{}", end_of(if errors.is_empty() { &err } else { &errors })));
    }
    // A file below `tests` is a program of its own. The others are parts of a library or a program, and only that knows which.
    let same = |one: &Path, other: &Path| crate::workspace::paths_same(one, other);
    built.sort_by_key(|it| test.file.as_deref().is_none_or(|file| !same(&it.source, file)));
    let line = format!("{}: test", test.full_name);
    for it in built {
        let program = it.program.to_string_lossy().into_owned();
        let has = said_by(&it.package, &program, &["--list", "--format", "terse"], TO_LIST, stop).is_ok_and(|(_, out, _)| out.lines().any(|it| it.trim_end() == line));
        if has {
            let args = [test.full_name.as_str(), "--exact", "--nocapture", "--include-ignored", "--test-threads=1"].map(str::to_owned).to_vec();
            let mut options = options(program, args, &it.package);
            options.rust = true;
            options.environment.push(("CARGO_MANIFEST_DIR".to_owned(), it.package.to_string_lossy().into_owned()));
            return Ok(Ready::Program { adapter: "lldb-dap", options });
        }
    }
    Err(format!("No program that Cargo has built has a test {}.", test.full_name))
}

// ---------------------------------------------------------------------------------------------

/// `dir/test_x.py::Class::test_y` as `dir.test_x.Class.test_y`.
fn dotted(node: &str) -> String {
    let (file, rest) = node.split_once("::").unwrap_or((node, ""));
    let file = file.trim_end_matches(".py").replace(['/', '\\'], ".");
    if rest.is_empty() { file } else { format!("{file}.{}", rest.replace("::", ".")) }
}

fn python(project: &TestProject, test: &TestCase) -> Result<Ready, String> {
    let python = find_python().ok_or("Python isn't installed here.")?;
    let has = |module: &str| {
        let look = format!("import importlib.util, sys; sys.exit(0 if importlib.util.find_spec('{module}') else 3)");
        let mut command = horizon_tooling::process::hidden(&python);
        command.args(["-c", &look]).current_dir(std::env::temp_dir());
        programs::ask(command, TO_LIST).is_some_and(|said| said.ok)
    };
    if !has("debugpy") {
        return Err(format!("{python} has no debugpy, which debugs Python. `{python} -m pip install debugpy` brings it."));
    }
    let (module, args) = if has("pytest") {
        ("pytest", vec!["-p".to_owned(), "no:cacheprovider".to_owned(), "--color=no".to_owned(), test.full_name.clone()])
    } else {
        ("unittest", vec!["-v".to_owned(), dotted(&test.full_name)])
    };
    let mut options = options("", args, &project.root);
    options.module = Some(module.to_owned());
    options.interpreter = Some(python);
    Ok(Ready::Program { adapter: "debugpy", options })
}

// ---------------------------------------------------------------------------------------------

/// The number of the process in the line with which a test host says that it waits.
fn waiting_process(line: &str) -> Option<u32> {
    let rest = line.trim().strip_prefix("Process Id:")?;
    rest.split(',').next()?.trim().parse().ok()
}

fn dotnet(project: &TestProject, test: &TestCase, stop: &dyn Fn() -> bool) -> Result<Ready, String> {
    let program = locate_on_path("dotnet").ok_or("The .NET SDK isn't installed here.")?;
    let mut command: Command = horizon_tooling::process::hidden(program);
    let name = std::slice::from_ref(&test.full_name);
    command.arg("test").arg(&project.manifest).args(["--nologo", "--filter", &super::runners::dotnet_filter(name)]);
    command.current_dir(&project.root).env("VSTEST_HOST_DEBUG", "1").env("DOTNET_CLI_UI_LANGUAGE", "en").env("DOTNET_NOLOGO", "1");
    command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut runner = programs::start(command).map_err(|why| format!("dotnet didn't start: {why}"))?;
    let (send, said) = mpsc::channel();
    lines_of(runner.child.stdout.take(), send.clone());
    lines_of(runner.child.stderr.take(), send);
    let end = Instant::now() + TO_BUILD;
    let mut all = String::new();
    loop {
        match said.recv_timeout(Duration::from_millis(100)) {
            Ok(line) => {
                if let Some(process) = waiting_process(&line) {
                    // The rest is read on, or the runner would stand still once the pipe is full.
                    std::thread::spawn(move || said.into_iter().for_each(drop));
                    return Ok(Ready::Waits { adapter: "netcoredbg", process, runner });
                }
                all.push_str(&line);
                all.push('\n');
            }
            Err(RecvTimeoutError::Disconnected) => {
                return Err(format!("The test host didn't start, and only the test hosts of VSTest wait for a debugger.\n{}", end_of(&all)));
            }
            Err(RecvTimeoutError::Timeout) if stop() => return Err("Stopped.".to_owned()),
            Err(RecvTimeoutError::Timeout) if Instant::now() > end => return Err("The test host didn't start in time.".to_owned()),
            Err(RecvTimeoutError::Timeout) => {}
        }
    }
}

fn lines_of(pipe: Option<impl Read + Send + 'static>, send: mpsc::Sender<String>) {
    let Some(pipe) = pipe else { return };
    std::thread::spawn(move || {
        for line in BufReader::new(pipe).split(b'\n').map_while(Result::ok) {
            if send.send(String::from_utf8_lossy(&line).trim_end().to_owned()).is_err() {
                break;
            }
        }
    });
}

// ---------------------------------------------------------------------------------------------

fn ctest(project: &TestProject, test: &TestCase, stop: &dyn Fn() -> bool) -> Result<Ready, String> {
    let root = project.root.as_path();
    let into = native::cmake_folder(root);
    let is_new = into.is_none();
    let into = into.unwrap_or_else(|| root.join("build")).to_string_lossy().into_owned();
    if is_new {
        let (ok, out, err) = said_by(root, "cmake", &["-S", ".", "-B", &into, "-DCMAKE_BUILD_TYPE=Debug"], TO_BUILD, stop)?;
        if !ok {
            return Err(format!("CMake can't prepare the build.\n{}", end_of(&(out + &err))));
        }
    }
    let (ok, out, err) = said_by(root, "cmake", &["--build", &into, "--config", "Debug"], TO_BUILD, stop)?;
    if !ok {
        return Err(format!("The test doesn't build.\n{}", end_of(&(out + &err))));
    }
    let (_, out, err) = said_by(root, "ctest", &["--test-dir", &into, "-C", "Debug", "--show-only=json-v1"], TO_LIST, stop)?;
    let options = from_ctest(&out, &test.full_name, Path::new(&into)).ok_or_else(|| format!("CTest knows no test {}.\n{}", test.full_name, end_of(&err)))?;
    Ok(Ready::Program { adapter: "lldb-dap", options })
}

/// The program of a test in what `ctest --show-only=json-v1` says, with its folder and its environment.
fn from_ctest(said: &str, name: &str, built: &Path) -> Option<LaunchOptions> {
    let said: Value = serde_json::from_str(said.get(said.find('{')?..)?).ok()?;
    let test = said["tests"].as_array()?.iter().find(|it| it["name"] == name)?;
    let mut command = test["command"].as_array()?.iter().filter_map(|word| word.as_str().map(str::to_owned));
    let property = |wanted: &str| test["properties"].as_array()?.iter().find(|it| it["name"] == wanted).map(|it| &it["value"]);
    let folder = property("WORKING_DIRECTORY").and_then(Value::as_str).map_or_else(|| built.to_path_buf(), PathBuf::from);
    let program = command.next()?;
    let mut options = options(program, command.collect(), &folder);
    let environment = property("ENVIRONMENT").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str);
    options.environment = environment.filter_map(|pair| pair.split_once('=')).map(|(name, value)| (name.to_owned(), value.to_owned())).collect();
    Some(options)
}

// ---------------------------------------------------------------------------------------------

fn go(project: &TestProject, test: &TestCase) -> Result<Ready, String> {
    // The debugger builds the package itself.
    let folder = test.file.as_deref().and_then(Path::parent).unwrap_or(&project.root);
    let name = test.name.split('/').map(|part| format!("^{part}$")).collect::<Vec<_>>().join("/");
    let mut options = options(folder.to_string_lossy(), vec!["-test.v".to_owned(), "-test.run".to_owned(), name], folder);
    options.more.push(("mode".to_owned(), "test".into()));
    Ok(Ready::Program { adapter: "delve", options })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cargo_says_where_its_test_programs_are() {
        let said = concat!(
            r#"{"reason":"compiler-artifact","manifest_path":"/shop/Cargo.toml","target":{"kind":["lib"],"src_path":"/shop/src/lib.rs"},"profile":{"test":false},"executable":null}"#,
            "\n",
            r#"{"reason":"compiler-artifact","manifest_path":"/shop/Cargo.toml","target":{"kind":["test"],"src_path":"/shop/tests/cart.rs"},"profile":{"test":true},"executable":"/shop/target/debug/deps/cart-1"}"#,
            "\n",
            r#"{"reason":"compiler-message","message":{"level":"error","rendered":"error: no"}}"#,
            "\n",
            r#"{"reason":"build-finished","success":false}"#,
        );
        let (built, errors) = built_by_cargo(said);
        assert_eq!(built, [Built { program: "/shop/target/debug/deps/cart-1".into(), source: "/shop/tests/cart.rs".into(), package: "/shop".into() }]);
        assert_eq!(errors, "error: no");
    }

    #[test]
    fn ctest_says_what_a_test_runs() {
        let said = r#"{"kind":"ctestInfo","tests":[{"name":"Cart.Adds","command":["/b/cart_test","--gtest_filter=Cart.Adds"],"properties":[{"name":"WORKING_DIRECTORY","value":"/b/tests"},{"name":"ENVIRONMENT","value":["LEVEL=3"]}]},{"name":"plain","command":["/b/plain"],"properties":[]},{"name":"not built","properties":[]}]}"#;
        let of = |name: &str| from_ctest(said, name, Path::new("/b"));
        let adds = of("Cart.Adds").expect("a test");
        assert_eq!((adds.program.as_str(), adds.working_directory.as_str(), adds.arguments), ("/b/cart_test", "/b/tests", vec!["--gtest_filter=Cart.Adds".to_owned()]));
        assert_eq!(adds.environment, [("LEVEL".to_owned(), "3".to_owned())]);
        assert_eq!(of("plain").expect("a test").working_directory, "/b");
        assert!(of("not built").is_none() && of("none").is_none());
    }

    #[test]
    fn the_test_host_of_dotnet_says_its_number() {
        assert_eq!(waiting_process("Process Id: 4711, Name: testhost"), Some(4711));
        assert_eq!(waiting_process("Host debugging is enabled. Please attach debugger to testhost process to continue."), None);
        assert_eq!(dotted("tests/test_cart.py::Cart::test_adds"), "tests.test_cart.Cart.test_adds");
    }

    #[test]
    fn a_harness_has_the_lines_of_its_file_and_goes_away() {
        let folder = tempfile::tempdir().expect("a folder");
        let file = folder.path().join("Doors.hor");
        std::fs::write(&file, "func help(): bool => true;\nfunc test_door(): bool => help();\n").expect("written");
        let harness = Harness::write(&file, "test_door").expect("a harness");
        let text = std::fs::read_to_string(&harness.file).expect("it is there");
        assert!(text.starts_with("func help(): bool => true;\nfunc test_door()") && text.contains("func main()"), "{text}");
        assert_eq!((harness.lines, harness.header), (2, 1));
        let path = harness.file.clone();
        drop(harness);
        assert!(!path.exists());
        assert!(Harness::write(&file, "test_window").is_err());
    }
}
