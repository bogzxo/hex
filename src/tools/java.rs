//! What Hex asks the language server of Java for. Its debugger, java-debug, is a plugin of that server: the server loads it, builds
//! the project, knows the class path of a program and then listens for a debugging session on a port of this machine.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use horizon_tooling::{ADAPTER_LISTENS, Answer, LanguageServer, LaunchOptions, file_uri};
use serde_json::{Value, json};

use super::catalog::{DebugAdapterSpec, LanguageServerSpec, locate_on_path};
use super::debug::DebugLaunchConfig;
use super::debuggers;

/// The command of the server in the catalog, and the name of its download.
pub const SERVER: &str = "jdtls";
pub const DEBUGGER: &str = "java-debug";
pub const LANGUAGE: &str = "java";

/// The first time Maven or Gradle load what the project needs.
const LOADS_WITHIN: Duration = Duration::from_secs(15 * 60);
const ANSWERS_WITHIN: Duration = Duration::from_secs(5 * 60);
/// How often somebody who waits looks whether it is stopped.
const LOOK: Duration = Duration::from_millis(100);

/// How the server is started that Hex has fetched, for a folder: the Java for it and what that is given. `None` when either is missing.
#[must_use]
pub fn fetched_server(root: &Path) -> Option<(PathBuf, Vec<String>)> {
    let launcher = debuggers::fetched(SERVER)?;
    let home = std::env::var_os("JAVA_HOME").map(|home| PathBuf::from(home).join("bin").join(format!("java{}", std::env::consts::EXE_SUFFIX)));
    let java = home.filter(|java| java.is_file()).or_else(|| locate_on_path("java"))?;
    let kept = crate::profile::user_root()?.join("java");
    let arguments = arguments(&launcher, &kept, &crate::settings::backup_key_of(Some(root), ""));
    Some((java, arguments))
}

/// What the script `jdtls` of the server gives Java. That script needs Python, so Hex does without it.
fn arguments(launcher: &Path, kept: &Path, folder: &str) -> Vec<String> {
    let system = match (std::env::consts::OS, std::env::consts::ARCH) {
        ("windows", _) => "win",
        ("macos", "aarch64") => "mac_arm",
        ("macos", _) => "mac",
        (_, "aarch64") => "linux_arm",
        _ => "linux",
    };
    let home = launcher.ancestors().nth(2).unwrap_or(launcher);
    let shown = |path: &Path| path.to_string_lossy().into_owned();
    let mut arguments: Vec<String> = [
        "-Declipse.application=org.eclipse.jdt.ls.core.id1",
        "-Declipse.product=org.eclipse.jdt.ls.core.product",
        "-Dosgi.bundles.defaultStartLevel=4",
        "-Dosgi.checkConfiguration=true",
        // The archives of large projects are over the limits that Java 24 brought.
        "-Djdk.xml.maxGeneralEntitySizeLimit=0",
        "-Djdk.xml.totalEntitySizeLimit=0",
        "-Dosgi.sharedConfiguration.area.readOnly=true",
        "-Dosgi.configuration.cascaded=true",
        // Without it the server puts `.project`, `.classpath` and `.settings` into the project.
        "-Djava.import.generatesMetadataFilesAtProjectRoot=false",
        "--add-modules=ALL-SYSTEM",
        "--add-opens=java.base/java.util=ALL-UNNAMED",
        "--add-opens=java.base/java.lang=ALL-UNNAMED",
    ]
    .map(str::to_owned)
    .to_vec();
    arguments.push(format!("-Dosgi.sharedConfiguration.area={}", shown(&home.join(format!("config_{system}")))));
    // One server locks what it keeps, so each folder has its own.
    let kept = kept.join(folder);
    arguments.extend(["-jar".to_owned(), shown(launcher), "-configuration".to_owned(), shown(&kept.join("configuration")), "-data".to_owned(), shown(&kept.join("workspace"))]);
    arguments
}

/// Lets the server load the debugger, if it is there.
pub fn load_debugger(spec: &mut LanguageServerSpec, configured: Option<&str>) {
    let plugin = configured.map(PathBuf::from).filter(|path| path.is_file()).or_else(|| debuggers::fetched(DEBUGGER));
    if let Some(plugin) = plugin {
        spec.initialization_options = Some(super::lifecycle::merge_json(spec.initialization_options.take(), &json!({ "bundles": [plugin] })));
    }
}

/// Whether a server was started with its debugger.
#[must_use]
pub fn has_debugger(spec: &LanguageServerSpec) -> bool {
    spec.initialization_options.as_ref().is_some_and(|options| options["bundles"].as_array().is_some_and(|bundles| !bundles.is_empty()))
}

/// A program that the server is asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wanted {
    pub name: String,
    /// The folder of the module.
    pub folder: PathBuf,
    /// Its `pom.xml` or `build.gradle`, which may name the class to start.
    pub manifest: PathBuf,
    /// The file on the screen, which may be the one to start.
    pub file: Option<PathBuf>,
    /// How the names of libraries begin that only run as modules, as the stack of the project says.
    pub as_modules: Vec<String>,
}

impl Wanted {
    #[must_use]
    pub fn of(config: &super::LaunchConfiguration, file: Option<PathBuf>) -> Self {
        Self { name: config.name.clone(), folder: config.working_directory.clone(), manifest: config.entry.clone(), file, as_modules: config.stack.map(|stack| stack.as_modules.clone()).unwrap_or_default() }
    }
}

/// Everything that java-debug needs to start a program.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Prepared {
    /// Where the debugger listens.
    pub port: u16,
    pub class: String,
    project: String,
    modules: Vec<String>,
    /// The modules are libraries of a program that is none itself, so nothing in it asks for them.
    adds_modules: bool,
    classes: Vec<String>,
    /// The Java of the project.
    java: Option<String>,
}

impl Prepared {
    /// What the launch has beside what every launch has.
    #[must_use]
    pub fn launch(&self, arguments: &[String]) -> Vec<(String, Value)> {
        let paths = self.classes.iter().chain(&self.modules).map(String::len).sum::<usize>();
        // A command of Windows has at most 32 KB, and the libraries of Spring Boot alone may fill that.
        let shorter = if paths > 20_000 { "argfile" } else { "none" };
        let one = |name: &str, value: Value| (name.to_owned(), value);
        let mut launch = vec![
            one("program", Value::Null),
            one("mainClass", self.class.as_str().into()),
            one("projectName", self.project.as_str().into()),
            one("modulePaths", self.modules.clone().into()),
            one("classPaths", self.classes.clone().into()),
            one("shortenCommandLine", shorter.into()),
            one("args", one_line(arguments, cfg!(windows)).into()),
            one("stepFilters", step_filters()),
        ];
        if self.adds_modules {
            launch.push(one("vmArgs", "--add-modules=ALL-MODULE-PATH".into()));
        }
        launch.extend(self.java.as_ref().map(|java| one("javaExec", java.as_str().into())));
        launch
    }
}

/// The session with a program that listens for the debugger, which itself listens at `port`.
#[must_use]
pub fn listening(mut adapter: DebugAdapterSpec, port: u16, mut options: LaunchOptions) -> DebugLaunchConfig {
    adapter.args = vec![format!("{ADAPTER_LISTENS}{port}")];
    options.kind.clone_from(&adapter.dap_kind);
    DebugLaunchConfig { adapter, options, terminate_on_stop: true, page: None, beside: Vec::new() }
}

/// Stepping goes over the libraries of Java and of the usual test runners, whose source isn't in the project.
fn step_filters() -> Value {
    json!({
        "skipClasses": ["java.*", "javax.*", "jdk.*", "sun.*", "com.sun.*", "org.junit.*", "junit.*"],
        "skipSynthetics": true,
        "skipStaticInitializers": false,
        "skipConstructors": false,
    })
}

/// How the debugger goes into a program that listens for it at `port`.
#[must_use]
pub fn attach(port: u16) -> Vec<(String, Value)> {
    vec![
        ("program".to_owned(), Value::Null),
        ("request".to_owned(), "attach".into()),
        ("hostName".to_owned(), "127.0.0.1".into()),
        ("port".to_owned(), port.into()),
        ("stepFilters".to_owned(), step_filters()),
    ]
}

/// Arguments in one line, as java-debug takes them apart again: by the rules of C on Windows and by those of a shell elsewhere.
fn one_line(arguments: &[String], windows: bool) -> String {
    let quoted = |word: &String| {
        if !word.is_empty() && !word.contains(|c: char| c.is_whitespace() || c == '"' || c == '\'' || c == '\\' && !windows) {
            return word.clone();
        }
        if !windows {
            return format!("\"{}\"", word.replace('\\', "\\\\").replace('"', "\\\""));
        }
        let (mut line, mut held) = ("\"".to_owned(), 0);
        for letter in word.chars() {
            // A backslash counts for one, except in front of a quote.
            held = if letter == '\\' { held + 1 } else { line.push_str(&"\\".repeat(if letter == '"' { held + 1 } else { 0 })); 0 };
            line.push(letter);
        }
        line + &"\\".repeat(held) + "\""
    };
    arguments.iter().map(quoted).collect::<Vec<_>>().join(" ")
}

/// A class with a `main`, as the server lists them.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Start {
    /// With its module in front, `shop/com.shop.Till`, where there is one.
    class: String,
    project: String,
    file: PathBuf,
}

/// The class to start: that of the file on the screen, the one that the manifest names, or the only one.
fn choose(starts: &[Start], wanted: &Wanted, manifest: &str) -> Result<Start, String> {
    let of_file = |start: &&Start| wanted.file.as_ref().is_some_and(|file| crate::workspace::paths_same(file, &start.file));
    let named = |start: &&Start| {
        let class = start.class.rsplit('/').next().unwrap_or(&start.class);
        // Whole names only: `com.shop.App` isn't in `com.shop.Apple`.
        manifest.match_indices(class).any(|(at, _)| !manifest[at + class.len()..].starts_with(|c: char| c.is_alphanumeric() || c == '_' || c == '.'))
    };
    let found = starts.iter().find(of_file).or_else(|| starts.iter().find(named)).or(if let [only] = starts { Some(only) } else { None });
    found.cloned().ok_or_else(|| match starts {
        [] => format!("{} has no class with a main method.", wanted.name),
        _ => {
            let names: Vec<&str> = starts.iter().map(|start| start.class.as_str()).collect();
            format!("{} has several programs: {}. Open the file of one and press F5.", wanted.name, names.join(", "))
        }
    })
}

/// Asks the server for all that a session needs. `ask` runs one of its commands and gives what came of it.
fn prepare_with(ask: &mut dyn FnMut(&str, Value) -> Result<Value, String>, wanted: &Wanted) -> Result<Prepared, String> {
    let folder = file_uri(&wanted.folder.to_string_lossy());
    let said = ask("vscode.java.resolveMainClass", json!([folder]))?;
    let starts: Vec<Start> = said
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|one| Some(Start { class: one["mainClass"].as_str()?.to_owned(), project: one["projectName"].as_str().unwrap_or_default().to_owned(), file: PathBuf::from(one["filePath"].as_str().unwrap_or_default()) }))
        .collect();
    let manifest = std::fs::read_to_string(&wanted.manifest).unwrap_or_default();
    let Start { class, project, .. } = choose(&starts, wanted, &manifest)?;
    // This one takes its parameters as text.
    let build = json!({ "mainClass": class, "projectName": project, "isFullBuild": false }).to_string();
    match ask("vscode.java.buildWorkspace", json!([build]))?.as_i64() {
        Some(0) => return Err("The build failed.".to_owned()),
        Some(2) => return Err(format!("{} has compile errors.", wanted.name)),
        Some(3) => return Err("The build was canceled.".to_owned()),
        _ => {}
    }
    let paths = ask("vscode.java.resolveClasspath", json!([class, project]))?;
    let list = |at: usize| paths[at].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_owned).collect::<Vec<_>>();
    let (mut modules, mut classes) = (list(0), list(1));
    let adds_modules = modules.is_empty() && {
        let is_module = |path: &String| Path::new(path).file_name().is_some_and(|name| wanted.as_modules.iter().any(|start| name.to_string_lossy().starts_with(start.as_str())));
        (modules, classes) = classes.into_iter().partition(is_module);
        !modules.is_empty()
    };
    let java = ask("vscode.java.resolveJavaExecutable", json!([class, project])).ok().and_then(|java| java.as_str().map(str::to_owned));
    let port = port_with(ask)?;
    Ok(Prepared { port, modules, adds_modules, classes, class, project, java })
}

/// Where the debugger of the server listens. The server starts it when it is asked first.
fn port_with(ask: &mut dyn FnMut(&str, Value) -> Result<Value, String>) -> Result<u16, String> {
    let port = ask("vscode.java.startDebugSession", json!([]))?;
    port.as_u64().and_then(|port| u16::try_from(port).ok()).ok_or_else(|| "The debugger doesn't accept connections.".to_owned())
}

/// Waits until the server has read the projects, and gives what runs a command of it. Never on the thread of the window.
fn asking<'a>(server: &'a LanguageServer, stop: &'a dyn Fn() -> bool) -> Result<impl FnMut(&str, Value) -> Result<Value, String> + 'a, String> {
    let began = Instant::now();
    while !server.has_loaded() {
        if stop() {
            return Err("Stopped".to_owned());
        }
        if !server.is_running() {
            return Err(format!("The Java language server ended. {}", server.failure().unwrap_or_default()).trim_end().to_owned());
        }
        if began.elapsed() > LOADS_WITHIN {
            return Err("The Java language server didn't finish loading the project.".to_owned());
        }
        std::thread::sleep(LOOK);
    }
    Ok(move |command: &str, arguments: Value| {
        let asked = server.custom_request("workspace/executeCommand", json!({ "command": command, "arguments": arguments }));
        let asked = asked.ok_or("The Java language server isn't running.")?;
        let until = Instant::now() + ANSWERS_WITHIN;
        loop {
            match asked.wait(LOOK) {
                Some(Answer::Custom(said)) => return Ok(said),
                Some(Answer::Failed(why)) => return Err(why.to_string()),
                Some(_) => return Err("The Java language server gave no answer.".to_owned()),
                None if stop() || Instant::now() > until => {
                    asked.discard();
                    return Err(if stop() { "Stopped" } else { "The Java language server didn't answer in time." }.to_owned());
                }
                None => {}
            }
        }
    })
}

/// Builds the project and finds out how its program is debugged. It takes as long as the server needs, so it belongs on a thread.
pub fn prepare(server: &LanguageServer, wanted: &Wanted, stop: &dyn Fn() -> bool) -> Result<Prepared, String> {
    prepare_with(&mut asking(server, stop)?, wanted)
}

/// Where the debugger listens, for a program that waits for one.
pub fn port(server: &LanguageServer, stop: &dyn Fn() -> bool) -> Result<u16, String> {
    port_with(&mut asking(server, stop)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wanted(folder: &Path, file: Option<&str>) -> Wanted {
        Wanted { name: "shop".to_owned(), folder: folder.to_path_buf(), manifest: folder.join("pom.xml"), file: file.map(|file| folder.join(file)), as_modules: Vec::new() }
    }

    #[test]
    fn the_server_is_asked_in_turn_and_the_launch_has_its_answers() {
        let folder = tempfile::tempdir().unwrap();
        let mut asked = Vec::new();
        let mut ask = |command: &str, arguments: Value| {
            asked.push(command.rsplit('.').next().unwrap().to_owned());
            Ok(match asked.last().unwrap().as_str() {
                "resolveMainClass" => {
                    assert!(arguments[0].as_str().unwrap().starts_with("file:///"), "{arguments}");
                    json!([{ "mainClass": "shop/com.shop.Till", "projectName": "shop", "filePath": "Till.java" }])
                }
                "buildWorkspace" => {
                    let build: Value = serde_json::from_str(arguments[0].as_str().unwrap()).unwrap();
                    assert_eq!((&build["projectName"], &build["isFullBuild"]), (&json!("shop"), &json!(false)));
                    json!(1)
                }
                "resolveClasspath" => json!([["modules"], ["classes", "a.jar"]]),
                "resolveJavaExecutable" => json!("java"),
                _ => json!(50123),
            })
        };
        let prepared = prepare_with(&mut ask, &wanted(folder.path(), None)).unwrap();
        assert_eq!(asked, ["resolveMainClass", "buildWorkspace", "resolveClasspath", "resolveJavaExecutable", "startDebugSession"]);
        assert_eq!(prepared.port, 50123);
        let launch: serde_json::Map<String, Value> = prepared.launch(&["two words".to_owned()]).into_iter().collect();
        assert_eq!((&launch["mainClass"], &launch["modulePaths"], &launch["classPaths"]), (&json!("shop/com.shop.Till"), &json!(["modules"]), &json!(["classes", "a.jar"])));
        assert_eq!((&launch["args"], &launch["javaExec"], &launch["program"]), (&json!("\"two words\""), &json!("java"), &Value::Null));

        let mut broken = |command: &str, _: Value| Ok(if command.ends_with("resolveMainClass") { json!([{ "mainClass": "Till", "projectName": "shop" }]) } else { json!(2) });
        assert_eq!(prepare_with(&mut broken, &wanted(folder.path(), None)).unwrap_err(), "shop has compile errors.");
    }

    #[test]
    fn libraries_that_only_run_as_modules_are_given_as_modules() {
        let folder = tempfile::tempdir().unwrap();
        let start = |modules: Value| {
            let mut ask = |command: &str, _: Value| {
                Ok(match command.rsplit('.').next().unwrap() {
                    "resolveMainClass" => json!([{ "mainClass": "shop.Main", "projectName": "shop" }]),
                    "resolveClasspath" => json!([modules, ["bin/main", "libs/javafx-base-25.jar", "libs/gson.jar"]]),
                    "startDebugSession" => json!(50123),
                    _ => json!(1),
                })
            };
            let wanted = Wanted { as_modules: vec!["javafx-".to_owned()], ..wanted(folder.path(), None) };
            prepare_with(&mut ask, &wanted).unwrap().launch(&[]).into_iter().collect::<serde_json::Map<String, Value>>()
        };
        let launch = start(json!([]));
        assert_eq!((&launch["modulePaths"], &launch["classPaths"]), (&json!(["libs/javafx-base-25.jar"]), &json!(["bin/main", "libs/gson.jar"])));
        assert_eq!(launch["vmArgs"], "--add-modules=ALL-MODULE-PATH");
        // A program that is a module itself says what it needs.
        let launch = start(json!(["bin/main"]));
        assert_eq!(launch["modulePaths"], json!(["bin/main"]));
        assert!(!launch.contains_key("vmArgs"));
    }

    #[test]
    fn of_several_programs_the_one_on_the_screen_or_in_the_manifest_starts() {
        let folder = tempfile::tempdir().unwrap();
        let start = |class: &str| Start { class: class.to_owned(), project: "shop".to_owned(), file: folder.path().join(format!("{class}.java")) };
        let all = [start("com.shop.App"), start("com.shop.Apple"), start("com.shop.Tool")];
        let chosen = |starts: &[Start], file: Option<&str>, manifest: &str| choose(starts, &wanted(folder.path(), file), manifest).map(|start| start.class);
        assert_eq!(chosen(&all, Some("com.shop.Tool.java"), "").as_deref(), Ok("com.shop.Tool"));
        assert_eq!(chosen(&all, Some("Other.java"), "<mainClass>com.shop.Apple</mainClass>").as_deref(), Ok("com.shop.Apple"));
        assert_eq!(chosen(&all[..1], None, "").as_deref(), Ok("com.shop.App"));
        assert!(chosen(&all, None, "").unwrap_err().contains("several programs: com.shop.App, com.shop.Apple, com.shop.Tool"));
        assert_eq!(chosen(&[], None, "").unwrap_err(), "shop has no class with a main method.");
    }

    #[test]
    fn arguments_come_out_of_their_line_as_they_went_in() {
        let line = |words: &[&str], windows| one_line(&words.iter().map(|&word| word.to_owned()).collect::<Vec<_>>(), windows);
        assert_eq!(line(&["a", "b c", ""], true), r#"a "b c" """#);
        assert_eq!(line(&[r"C:\a b\", r#"say "yes""#, r"C:\a"], true), r#""C:\a b\\" "say \"yes\"" C:\a"#);
        assert_eq!(line(&[r"a\b", r#"say "yes""#, "it's"], false), r#""a\\b" "say \"yes\"" "it's""#);
    }

    #[test]
    fn the_server_that_was_fetched_keeps_each_folder_for_itself() {
        let launcher = Path::new("debuggers").join("jdtls").join("plugins").join("launcher.jar");
        let given = arguments(&launcher, Path::new("kept"), "0123");
        let after = |name: &str| given[given.iter().position(|word| word == name).unwrap() + 1].clone();
        assert_eq!(Path::new(&after("-jar")), launcher);
        assert_eq!(Path::new(&after("-data")), Path::new("kept").join("0123").join("workspace"));
        let shared = given.iter().find_map(|word| word.strip_prefix("-Dosgi.sharedConfiguration.area=")).unwrap();
        assert!(Path::new(shared).starts_with(Path::new("debuggers").join("jdtls")), "{shared}");
        assert!(given.iter().position(|word| word == "-jar").unwrap() > 10, "what is for Java stands in front");
    }
}
