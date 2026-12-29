//! Looks for what the languages need, and runs the commands that install what is missing. Both work beside the window, and nothing
//! is installed that nobody asked for.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::Duration;

use crate::tools::catalog::{DebugAdapterSpec, ServerCatalog, find_version, locate_in_dirs, refreshed_process_path};
use crate::tools::debuggers;
use crate::tools::languages::DEBUGPY;
use crate::tools::python::Interpreter;
use crate::tools::languages::folder::Folder;
use crate::tools::lifecycle::ServerPolicy;
use crate::tools::programs::{self, Real};

/// How many programs are asked for their versions at the same time.
const AT_ONCE: usize = 6;
/// How often somebody who waits for a program looks whether it is stopped.
const LOOK: Duration = Duration::from_millis(50);

/// A program that was looked for.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Program {
    pub path: Option<PathBuf>,
    pub version: Option<String>,
}

/// What is there on this computer and in the folder, by the names of the catalog.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Found {
    pub tools: HashMap<String, Program>,
    pub servers: HashMap<String, Program>,
    pub debuggers: HashMap<String, Program>,
    pub folder: Folder,
    /// The Python of the folder.
    pub python: Option<Interpreter>,
}

/// What wakes the window when a thread has something to say.
pub type Wake = Option<Arc<dyn Fn() + Send + Sync>>;

/// What a step of an installation does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Does {
    Run { command: String, folder: Option<PathBuf> },
    /// Gets the debugger that stands in for this adapter.
    Fetch(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    pub name: String,
    /// `Installing Pyright`, as long as it is at work.
    pub at_work: String,
    pub does: Does,
}

impl Step {
    #[must_use]
    pub fn install(name: impl Into<String>, does: Does) -> Self {
        let name = name.into();
        Self { at_work: format!("Installing {name}"), name, does }
    }

    /// The command, if it is one that somebody could run too.
    #[must_use]
    pub fn line(&self) -> Option<&str> {
        match &self.does {
            Does::Run { command, .. } => Some(command),
            Does::Fetch(_) => None,
        }
    }
}

/// What to ask a program that was found for.
enum Asked<'a> {
    Tool(&'a str),
    Server(&'a str),
    Debugger(&'a str),
}

/// Looks for all tools, servers and debuggers and reads the folder in `root`. The project in it only decides which programs are
/// started for their versions where `policy` trusts it. `adapter_paths` are the debuggers of the settings, and `python` is the one of
/// the folder.
pub fn look(catalog: &ServerCatalog, policy: &ServerPolicy, mut adapter_paths: BTreeMap<String, String>, root: Option<PathBuf>, python: Interpreter, wake: Wake) -> Receiver<Found> {
    let (policy, catalog) = (policy.clone(), catalog.clone());
    let (tell, found) = mpsc::channel();
    // debugpy is a part of the Python that has it.
    adapter_paths.insert(DEBUGPY.to_owned(), python.program.clone());
    thread::spawn(move || {
        let path_env = refreshed_process_path();
        let dirs: Vec<PathBuf> = std::env::split_paths(&path_env).collect();
        let trusted = root.as_deref().filter(|root| policy.trusts(root));
        // A server that rustup only stands in for isn't there.
        let real = |server: &str, found: PathBuf| match programs::real(&found, trusted.filter(|_| policy.is_server_enabled(server))) {
            Real::Here(path) => Some(path),
            Real::NotInstalled(_) | Real::NoAnswer => None,
        };
        let is_ours = |found: &PathBuf| programs::is_for_this_run(found);
        let folder = || root.as_deref().map(|root| Folder::read(root, trusted.is_some(), &catalog)).unwrap_or_default();
        let look_for = |asked: &Asked<'_>| -> Program {
            match asked {
                Asked::Tool(id) => {
                    let Some(tool) = catalog.tools().iter().find(|tool| tool.id == *id) else { return Program::default() };
                    let path = locate_in_dirs(&tool.command, &dirs).filter(is_ours);
                    let version = path.as_deref().and_then(|path| probe_version(path, &tool.args, &path_env));
                    Program { path, version }
                }
                Asked::Server(name) => {
                    let Some(spec) = catalog.server(name) else { return Program::default() };
                    let command = policy.command_override(name).unwrap_or_else(|| catalog.command_for(spec));
                    let path = if *name == crate::tools::hidl::HIDL_SERVER_NAME {
                        crate::tools::hidl::resolve_hidl_binary(Some(command))
                    } else {
                        let found = locate_in_dirs(command, &dirs).filter(is_ours).and_then(|found| real(name, found));
                        found.or_else(|| debuggers::fetched(command))
                    };
                    let version = path.as_deref().zip(spec.version_args.as_deref()).and_then(|(path, args)| probe_version(path, args, &path_env));
                    Program { path, version }
                }
                Asked::Debugger(id) => {
                    let Some(spec) = catalog.adapter(id) else { return Program::default() };
                    find_debugger(spec, adapter_paths.get(*id).map(String::as_str), &dirs, &path_env)
                }
            }
        };
        let tools = catalog.tools().iter().map(|tool| Asked::Tool(&tool.id));
        let servers = catalog.servers().iter().map(|spec| Asked::Server(&spec.name));
        let debuggers = catalog.adapters().iter().map(|spec| Asked::Debugger(&spec.id));
        let left: Mutex<VecDeque<Asked<'_>>> = Mutex::new(tools.chain(servers).chain(debuggers).collect());
        let all = Mutex::new(Found::default());
        thread::scope(|scope| {
            for _ in 0..AT_ONCE {
                scope.spawn(|| loop {
                    let next = left.lock().unwrap_or_else(PoisonError::into_inner).pop_front();
                    let Some(asked) = next else { return };
                    let program = look_for(&asked);
                    let mut all = all.lock().unwrap_or_else(PoisonError::into_inner);
                    match asked {
                        Asked::Tool(id) => all.tools.insert(id.to_owned(), program),
                        Asked::Server(name) => all.servers.insert(name.to_owned(), program),
                        Asked::Debugger(id) => all.debuggers.insert(id.to_owned(), program),
                    };
                });
            }
            let folder = folder();
            all.lock().unwrap_or_else(PoisonError::into_inner).folder = folder;
        });
        let mut all = all.into_inner().unwrap_or_else(PoisonError::into_inner);
        // An environment says it with its files.
        if let Some(environment) = python.environment() {
            let path = environment.has(DEBUGPY).then(|| environment.python.clone());
            all.debuggers.insert(DEBUGPY.to_owned(), Program { path, version: None });
        }
        all.python = Some(python);
        let _ = tell.send(all);
        if let Some(wake) = wake {
            wake();
        }
    });
    found
}

/// A debugger as F5 would find it.
fn find_debugger(spec: &DebugAdapterSpec, configured: Option<&str>, dirs: &[PathBuf], path_env: &std::ffi::OsStr) -> Program {
    if spec.id == DEBUGPY {
        let Some(python) = locate_in_dirs(configured.unwrap_or(&spec.command), dirs).filter(|found| programs::is_for_this_run(found)) else { return Program::default() };
        let args = ["-c", "import debugpy; print(debugpy.__version__)"].map(str::to_owned);
        let version = probe_version(&python, &args, path_env);
        return Program { path: version.is_some().then_some(python), version };
    }
    // One that runs in Node is a script, which is the first of what Node is told.
    let program = |spec: DebugAdapterSpec| spec.args.first().map(PathBuf::from).filter(|script| script.is_file()).unwrap_or_else(|| spec.command.into());
    let found = debuggers::located(spec, configured).map(program);
    Program { path: found.filter(|found| programs::is_for_this_run(found)), version: None }
}

fn probe_version(exe: &Path, args: &[String], path_env: &std::ffi::OsStr) -> Option<String> {
    let mut cmd = shell_command_for_exe(exe, args);
    cmd.env("PATH", path_env);
    let said = programs::ask(cmd, programs::VERSION_LIMIT)?;
    find_version(&format!("{}\n{}", said.out, said.err))
}

pub(crate) fn shell_command_for_exe(exe: &Path, args: &[String]) -> Command {
    #[cfg(windows)]
    {
        let is_script = exe
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("cmd") || e.eq_ignore_ascii_case("bat"));
        if is_script {
            let mut cmd = horizon_tooling::process::hidden("cmd.exe");
            cmd.args(["/d", "/c"]).arg(exe).args(args);
            return cmd;
        }
    }
    let mut cmd = horizon_tooling::process::hidden(exe);
    cmd.args(args);
    cmd
}

/// How an installation goes on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// The step of this number has begun.
    Began(usize),
    Said(String),
    /// So many bytes of a download are there.
    Got(u64),
    Ended(Result<(), Option<i32>>),
}

/// An installation that is at work. When this is dropped its program is ended with all that it has started.
#[derive(Debug)]
pub struct Runner {
    pub events: Receiver<Event>,
    stop: Arc<AtomicBool>,
}

impl Drop for Runner {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// Where the threads of an installation say what is new.
#[derive(Clone)]
struct Tell {
    tell: Sender<Event>,
    wake: Wake,
}

impl Tell {
    fn send(&self, event: Event) {
        if self.tell.send(event).is_ok()
            && let Some(wake) = &self.wake
        {
            wake();
        }
    }
}

/// Does one step after the other, without a window, until one fails.
#[must_use]
pub fn run(steps: Vec<Step>, wake: Wake) -> Runner {
    let (tell, events) = mpsc::channel();
    let tell = Tell { tell, wake };
    let stop = Arc::new(AtomicBool::new(false));
    let stopped = Arc::clone(&stop);
    thread::spawn(move || {
        let stopped = || stopped.load(Ordering::Relaxed);
        for (at, step) in steps.iter().enumerate() {
            tell.send(Event::Began(at));
            let done = match &step.does {
                Does::Run { command, folder } => run_command(command, folder.as_deref(), &tell, &stopped),
                Does::Fetch(adapter) => fetch(adapter, &tell, &stopped),
            };
            if stopped() {
                return;
            }
            if done.is_err() {
                tell.send(Event::Ended(done));
                return;
            }
        }
        tell.send(Event::Ended(Ok(())));
    });
    Runner { events, stop }
}

fn run_command(command: &str, folder: Option<&Path>, tell: &Tell, stopped: &dyn Fn() -> bool) -> Result<(), Option<i32>> {
    let mut cmd = build_install_command(command);
    // Installers write the `PATH` anew, and the next step may need what the last one brought.
    cmd.env("PATH", refreshed_process_path()).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    if let Some(folder) = folder.filter(|folder| folder.is_dir()) {
        cmd.current_dir(folder);
    }
    let mut started = match programs::start(cmd) {
        Ok(started) => started,
        Err(why) => {
            tell.send(Event::Said(why.to_string()));
            return Err(None);
        }
    };
    let (out, err) = (started.child.stdout.take(), started.child.stderr.take());
    let readers = [out.map(|pipe| pass_on(pipe, tell)), err.map(|pipe| pass_on(pipe, tell))];
    let status = loop {
        match started.child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if !stopped() => thread::sleep(LOOK),
            _ => return Err(None),
        }
    };
    for reader in readers.into_iter().flatten() {
        let _ = reader.join();
    }
    if status.success() { Ok(()) } else { Err(status.code()) }
}

/// Says each line of `pipe`.
fn pass_on(pipe: impl Read + Send + 'static, tell: &Tell) -> thread::JoinHandle<()> {
    let tell = tell.clone();
    thread::spawn(move || {
        let mut pipe = BufReader::new(pipe);
        let mut line = Vec::new();
        while pipe.read_until(b'\n', &mut line).is_ok_and(|count| count > 0) {
            if let Some(line) = last_of(&String::from_utf8_lossy(&line)) {
                tell.send(Event::Said(line.to_owned()));
            }
            line.clear();
        }
    })
}

/// What is left to read of a line that its program has written over and over, as they do for a bar or a turning stroke.
fn last_of(line: &str) -> Option<&str> {
    let parts = line.trim_end_matches(['\r', '\n']).rsplit('\r').map(str::trim_end);
    parts.into_iter().find(|part| part.chars().any(char::is_alphanumeric))
}

fn fetch(adapter: &str, tell: &Tell, stopped: &dyn Fn() -> bool) -> Result<(), Option<i32>> {
    let Some(download) = debuggers::download_for(adapter) else { return Err(None) };
    let done = debuggers::fetch(download, || ());
    loop {
        match done.recv_timeout(LOOK) {
            Ok(Ok(_)) => return Ok(()),
            Ok(Err(why)) => {
                tell.send(Event::Said(why));
                return Err(None);
            }
            Err(RecvTimeoutError::Timeout) if !stopped() => {
                if let Some(bytes) = debuggers::so_far(&download) {
                    tell.send(Event::Got(bytes));
                }
            }
            Err(_) => return Err(None),
        }
    }
}

fn build_install_command(command: &str) -> Command {
    #[cfg(windows)]
    {
        let trimmed = command.trim();
        let lower = trimmed.to_ascii_lowercase();
        if lower.starts_with("powershell ")
            && let Some(idx) = lower.find(" -command ")
        {
            let raw_script = trimmed[idx + " -command ".len()..].trim();
            let script = raw_script
                .strip_prefix('"')
                .and_then(|s| s.strip_suffix('"'))
                .unwrap_or(raw_script);
            let mut cmd = horizon_tooling::process::hidden("powershell");
            cmd.args([
                "-NoProfile",
                "-ExecutionPolicy",
                "Bypass",
                "-Command",
                script,
            ]);
            return cmd;
        }
        let mut cmd = horizon_tooling::process::hidden("cmd.exe");
        cmd.args(["/d", "/c", trimmed]);
        cmd
    }
    #[cfg(not(windows))]
    {
        let mut cmd = horizon_tooling::process::hidden("sh");
        cmd.args(["-c", command]);
        cmd
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_that_was_written_over_says_its_last_words() {
        assert_eq!(last_of("  1.0 MB / 30 MB\r  12.0 MB / 30 MB\r\n"), Some("  12.0 MB / 30 MB"));
        assert_eq!(last_of("   - \r   \\ \r\n"), None, "a turning stroke says nothing");
        assert_eq!(last_of("Found Node.js\r\n"), Some("Found Node.js"));
    }

    /// Waits for the end of an installation and has all that came before it.
    fn all_of(runner: &Runner) -> Vec<Event> {
        let mut events = Vec::new();
        loop {
            events.push(runner.events.recv_timeout(Duration::from_secs(30)).expect("it ends"));
            if matches!(events.last(), Some(Event::Ended(_))) {
                return events;
            }
        }
    }

    fn step(command: &str) -> Step {
        Step::install("a", Does::Run { command: command.to_owned(), folder: None })
    }

    #[test]
    fn the_first_step_that_fails_is_the_last_one() {
        let done = all_of(&run(vec![step("echo first"), step("echo second")], None));
        assert_eq!(done, [Event::Began(0), Event::Said("first".to_owned()), Event::Began(1), Event::Said("second".to_owned()), Event::Ended(Ok(()))]);
        let failed = all_of(&run(vec![step("exit 7"), step("echo never")], None));
        assert_eq!(failed, [Event::Began(0), Event::Ended(Err(Some(7)))]);
    }

    #[test]
    fn an_installation_that_nobody_waits_for_ends() {
        let folder = tempfile::tempdir().expect("a folder");
        let there = folder.path().join("there");
        // It writes the file after three seconds, if it still runs then.
        let wait = if cfg!(windows) { "ping -n 4 127.0.0.1 >nul" } else { "sleep 3" };
        let step = Step::install("a", Does::Run { command: format!("echo begun&& {wait} && echo a> there"), folder: Some(folder.path().to_path_buf()) });
        let runner = run(vec![step], None);
        assert_eq!(runner.events.recv_timeout(Duration::from_secs(30)), Ok(Event::Began(0)));
        assert_eq!(runner.events.recv_timeout(Duration::from_secs(30)), Ok(Event::Said("begun".to_owned())));
        drop(runner);
        thread::sleep(Duration::from_millis(4500));
        assert!(!there.exists(), "it went on");
    }

    /// The `rust-toolchain.toml` of a project may name any folder of the computer, also one that came with the project.
    #[test]
    fn a_program_that_a_project_names_is_only_started_where_the_project_is_trusted() {
        use crate::tools::programs::tests::Toolchains;
        use crate::tools::python::Pythons;
        use crate::tools::{DocumentLifecycleOutcome, Tools};
        use std::time::{Duration, Instant};

        let there = Toolchains::new("trust");
        let mut tools = Tools::default();
        let mut spec = tools.catalog.server("rust").expect("one for Rust").clone();
        spec.command = there.stand_in.to_string_lossy().into_owned();
        tools.catalog.register_server(spec);
        tools.catalog.remove_server(crate::tools::hidl::HIDL_SERVER_NAME);
        tools.set_workspace_roots(Some(there.project.clone()), Vec::new());
        let probed = |tools: &Tools| {
            let answer = look(&tools.catalog, &tools.policy, BTreeMap::new(), Some(there.project.clone()), Pythons::of_machine(), None);
            let found = answer.recv_timeout(Duration::from_secs(60)).expect("an answer").servers.remove("rust").expect("Rust");
            (found.path.expect("a server"), found.version.expect("a version"))
        };

        let (path, version) = probed(&tools);
        assert!(path.starts_with(there.folder.join("own")) && version == "1.2.3", "{} {version}", path.display());
        let file = there.project.join("src/main.rs");
        let end = Instant::now() + Duration::from_secs(60);
        let notice = loop {
            match tools.on_document_opened(&file, Vec::new, Some("rust"), true) {
                DocumentLifecycleOutcome::Asking { .. } if Instant::now() < end => thread::sleep(Duration::from_millis(10)),
                DocumentLifecycleOutcome::NeedsTrust { notice } => break notice,
                other => panic!("{other:?}"),
            }
        };
        assert!(Path::new(&notice.command).starts_with(there.folder.join("own")), "{}", notice.command);
        assert!(!there.projects_ran());

        tools.trust_workspace(true);
        let (path, version) = probed(&tools);
        assert!(path.starts_with(&there.project) && version == "9.9.9", "{} {version}", path.display());
        assert!(there.projects_ran());
    }
}
