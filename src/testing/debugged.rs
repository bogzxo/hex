//! What a debugger needs to run one test, in every language that has both here.
//!
//! Finding that out builds the test, so it never happens on the thread of the window. The debugger itself is found by its name
//! in the catalog, and may be missing.

use std::io::{BufRead as _, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::{Duration, Instant};

use horizon_tooling::{LanguageServer, LaunchOptions};
use serde_json::Value;

use super::model::{TestCase, TestKind, TestProject};
use super::runners::hidl_program;
use super::{java, javascript, native};
use crate::tools::catalog::locate_on_path;
use crate::tools::hidl::{HIDL_ADAPTER_ID, HIDL_DAP_KIND};
use crate::tools::programs::{self, Started};
use crate::tools::python::Pythons;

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
    /// A program that waits for the debugger of Java, which listens at `port`.
    Listens { port: u16, options: LaunchOptions, runner: Started },
    /// A test of HIDL that plays in a scene, by the scene's path in the project.
    Scene { root: PathBuf, scene: String, test: String },
}

/// Builds the test and says how a debugger runs it. With the `seed` that it failed with it gets the same values again. `stop` ends
/// the build. `pythons` says which Python the folder has, and `java` is the server with the debugger of Java, where the test needs it.
pub fn ready(project: &TestProject, test: &TestCase, seed: Option<u64>, pythons: &Pythons, java: Option<&LanguageServer>, stop: &dyn Fn() -> bool) -> Result<Ready, String> {
    match project.kind {
        TestKind::Hidl => hidl(project, test, seed, stop),
        TestKind::Rust => rust(project, test, stop),
        TestKind::Python => python(project, test, pythons),
        TestKind::Dotnet => dotnet(project, test, stop),
        TestKind::CTest => ctest(project, test, stop),
        TestKind::JavaScript => javascript::debugged(project, test).map(|options| Ready::Program { adapter: "js-debug", options }),
        TestKind::Go => go(project, test),
        TestKind::Java => java.map_or_else(|| Err("The Java language server isn't running.".to_owned()), |server| of_java(project, test, server, stop)),
        TestKind::D => Err("dub builds all tests of a package into one program, so a single test can't be debugged. Debug the program instead.".to_owned()),
    }
}

/// Runs a program to its end and gives what it wrote, first what stood on the standard output.
fn said_by(folder: &Path, program: &str, args: &[&str], limit: Duration, stop: &dyn Fn() -> bool) -> Result<(bool, String, String), String> {
    let path = locate_on_path(program).ok_or_else(|| format!("{program} is not installed or not on the PATH."))?;
    let mut command = horizon_tooling::process::hidden(path);
    command.args(args).current_dir(folder).env("NO_COLOR", "1").env("CARGO_TERM_COLOR", "never");
    let said = programs::ask_until(command, limit, stop).ok_or_else(|| if stop() { "Stopped".to_owned() } else { format!("{program} timed out.") })?;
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

fn hidl(project: &TestProject, test: &TestCase, seed: Option<u64>, stop: &dyn Fn() -> bool) -> Result<Ready, String> {
    let file = test.file.as_deref().ok_or("The file of the test is unknown.")?;
    let name = dunce::simplified(file).to_string_lossy();
    if test.scene.is_none() {
        let mut options = options(name, Vec::new(), dunce::simplified(&project.root));
        options.kind = HIDL_DAP_KIND.to_owned();
        options.more.push(("test".to_owned(), test.name.as_str().into()));
        options.more.extend(seed.map(|seed| ("seed".to_owned(), seed.into())));
        return Ok(Ready::Program { adapter: HIDL_ADAPTER_ID, options });
    }
    let args = ["test", "--list", "--message-format", "json", "--only", test.name.as_str(), &name];
    let (_, out, err) = said_by(&project.root, &hidl_program(), &args, TO_BUILD, stop)?;
    let scene = out.lines().filter_map(|line| serde_json::from_str::<Value>(line).ok()).find(|it| it["test"] == test.name.as_str());
    let scene = scene.and_then(|it| Some(it["scene"].as_str()?.to_owned()));
    let scene = scene.ok_or_else(|| format!("Scene of {} not found.\n{}{}", test.name, end_of(&out), end_of(&err)))?;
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
        return Err(format!("The test build failed.\n{}", end_of(if errors.is_empty() { &err } else { &errors })));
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
    Err(format!("No program built by Cargo contains the test {}.", test.full_name))
}

// ---------------------------------------------------------------------------------------------

/// `dir/test_x.py::Class::test_y` as `dir.test_x.Class.test_y`.
fn dotted(node: &str) -> String {
    let (file, rest) = node.split_once("::").unwrap_or((node, ""));
    let file = file.trim_end_matches(".py").replace(['/', '\\'], ".");
    if rest.is_empty() { file } else { format!("{file}.{}", rest.replace("::", ".")) }
}

fn python(project: &TestProject, test: &TestCase, pythons: &Pythons) -> Result<Ready, String> {
    let python = pythons.for_place(&project.root);
    let python = python.path().ok_or("Python is not installed.")?.to_string_lossy().into_owned();
    let has = |module: &str| {
        let look = format!("import importlib.util, sys; sys.exit(0 if importlib.util.find_spec('{module}') else 3)");
        let mut command = horizon_tooling::process::hidden(&python);
        command.args(["-c", &look]).current_dir(std::env::temp_dir());
        programs::ask(command, TO_LIST).is_some_and(|said| said.ok)
    };
    if !has("debugpy") {
        return Err(format!("debugpy is not installed for {python}. Run `{python} -m pip install debugpy`."));
    }
    if let Some(command) = super::runners::plan_of_stack(project, Some(std::slice::from_ref(&test.full_name)), &python) {
        let mut args = command.args.into_iter();
        let script = command.cwd.join(args.next().unwrap_or_default());
        let mut options = options(script.to_string_lossy(), args.collect(), &command.cwd);
        options.interpreter = Some(python);
        return Ok(Ready::Program { adapter: "debugpy", options });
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
    let program = locate_on_path("dotnet").ok_or("The .NET SDK is not installed.")?;
    let mut command: Command = horizon_tooling::process::hidden(program);
    let name = std::slice::from_ref(&test.full_name);
    command.arg("test").arg(&project.manifest).args(["--nologo", "--filter", &super::runners::dotnet_filter(name)]);
    command.current_dir(&project.root).env("VSTEST_HOST_DEBUG", "1").env("DOTNET_CLI_UI_LANGUAGE", "en").env("DOTNET_NOLOGO", "1");
    let (process, runner) = until_it_waits(command, |line| waiting_process(line?), "Only VSTest test hosts can wait for a debugger.", stop)?;
    Ok(Ready::Waits { adapter: "netcoredbg", process, runner })
}

/// Starts what runs a test, and reads what it writes until `waits` finds in a line that it waits for a debugger. While nothing is
/// written `waits` is asked without a line. `hint` is said where that never happens.
fn until_it_waits<R>(mut command: Command, waits: impl Fn(Option<&str>) -> Option<R>, hint: &str, stop: &dyn Fn() -> bool) -> Result<(R, Started), String> {
    command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let name = Path::new(command.get_program()).file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let mut runner = programs::start(command).map_err(|why| format!("Can't start {name}: {why}"))?;
    let (send, said) = mpsc::channel();
    lines_of(runner.child.stdout.take(), send.clone());
    lines_of(runner.child.stderr.take(), send);
    let end = Instant::now() + TO_BUILD;
    let mut all = String::new();
    loop {
        let line = said.recv_timeout(Duration::from_millis(100));
        if let Some(found) = (!matches!(line, Err(RecvTimeoutError::Disconnected))).then(|| waits(line.as_deref().ok())).flatten() {
            // The rest is read on, or the runner would stand still once the pipe is full.
            std::thread::spawn(move || said.into_iter().for_each(drop));
            return Ok((found, runner));
        }
        match line {
            Ok(line) => {
                all.push_str(&line);
                all.push('\n');
            }
            Err(RecvTimeoutError::Disconnected) => return Err(format!("{}\n{}", format!("{name} ended before a test waited for the debugger. {hint}").trim_end(), end_of(&all))),
            Err(RecvTimeoutError::Timeout) if stop() => return Err("Stopped".to_owned()),
            Err(RecvTimeoutError::Timeout) if Instant::now() > end => return Err(format!("{name} didn't start the test in time.")),
            Err(RecvTimeoutError::Timeout) => {}
        }
    }
}

// ---------------------------------------------------------------------------------------------

fn of_java(project: &TestProject, test: &TestCase, server: &LanguageServer, stop: &dyn Fn() -> bool) -> Result<Ready, String> {
    // The server may still be reading the project, and a test that waits meanwhile would only be in the way.
    let port = crate::tools::java::port(server, stop)?;
    let waits_at = crate::tools::launch::free_port().ok_or("No free port is available.")?;
    let planned = java::commands(project, Some(std::slice::from_ref(&test.full_name)))?.pop().ok_or("Nothing runs this test.")?;
    let script = std::env::temp_dir().join(format!("hex_debugs_{waits_at}.gradle"));
    let planned = java::waiting(planned, waits_at, &script).map_err(|why| format!("Can't write {}: {why}", script.display()))?;
    let program = locate_on_path(&planned.program).ok_or_else(|| format!("{} is not installed or not on the PATH.", planned.program))?;
    let mut command: Command = horizon_tooling::process::hidden(program);
    command.args(&planned.args).current_dir(&planned.cwd);
    let waits = |line: Option<&str>| java::is_waiting(line, waits_at).then_some(());
    let begun = until_it_waits(command, waits, "", stop);
    let _ = std::fs::remove_file(&script);
    let ((), runner) = begun?;
    let mut options = options("", Vec::new(), &project.root);
    options.more = crate::tools::java::attach(waits_at);
    Ok(Ready::Listens { port, options, runner })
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
    let made = native::cmake_folder(root);
    let is_new = made.is_none();
    let first = crate::tools::cmake::Preparation::of(root, false);
    let into = made.as_ref().unwrap_or(&first.into).to_string_lossy().into_owned();
    if is_new {
        let words = first.arguments(&into);
        let words: Vec<&str> = words.iter().map(String::as_str).collect();
        let (ok, out, err) = said_by(root, "cmake", &words, TO_BUILD, stop)?;
        if !ok {
            return Err(format!("CMake configure failed.\n{}", end_of(&(out + &err))));
        }
    }
    let (ok, out, err) = said_by(root, "cmake", &["--build", &into, "--config", "Debug"], TO_BUILD, stop)?;
    if !ok {
        return Err(format!("The test build failed.\n{}", end_of(&(out + &err))));
    }
    let (_, out, err) = said_by(root, "ctest", &["--test-dir", &into, "-C", "Debug", "--show-only=json-v1"], TO_LIST, stop)?;
    let options = from_ctest(&out, &test.full_name, Path::new(&into)).ok_or_else(|| format!("CTest has no test {}.\n{}", test.full_name, end_of(&err)))?;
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
    fn a_test_of_hidl_is_started_by_its_sentence() {
        let root = Path::new("game");
        let test = crate::testing::hidl::tests_in("test \"it adds\" (a: int in 0 to 9) { assert a + 1 > a; }\n", &root.join("Sums.hor"), "Sums.hor").remove(0);
        let project = TestProject { id: String::new(), name: String::new(), kind: TestKind::Hidl, root: root.to_path_buf(), manifest: root.join("project.hor"), tests: Vec::new() };
        let of = |seed| match ready(&project, &test, seed, &Pythons::default(), None, &|| false) {
            Ok(Ready::Program { adapter, options }) => (adapter, options.program, options.more),
            _ => panic!("it is no program"),
        };
        let (adapter, program, more) = of(Some(4711));
        assert_eq!((adapter, Path::new(&program)), (HIDL_ADAPTER_ID, root.join("Sums.hor").as_path()));
        assert_eq!(more, [("test".to_owned(), Value::from("it adds")), ("seed".to_owned(), Value::from(4711))]);
        assert_eq!(of(None).2.len(), 1);
    }
}
