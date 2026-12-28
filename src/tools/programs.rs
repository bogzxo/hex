//! Programs that Hex asks something, such as their version, and rustup's stand-ins for programs that may not be there.
//!
//! rustup puts a program of every name it knows beside itself, whether that part is installed or not. The one for a
//! part that isn't installed looks for another program of its name, finds itself and starts that, twenty times one
//! inside the other. So it is never started to find out: rustup itself is asked, once for as long as Hex runs.

use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant};

/// How long a program may take to say its version.
pub const VERSION_LIMIT: Duration = Duration::from_secs(10);

/// How long rustup may take to say where a program is. It needs some hundredths of a second.
const RUSTUP_LIMIT: Duration = Duration::from_secs(5);

/// When rustup is asked again that gave no answer in time, as in the first seconds after the computer was started.
const ASKED_AGAIN: Duration = Duration::from_secs(30);

/// How long what a program said may take to arrive once it has ended. Only another program that holds its pipes, and
/// that couldn't be ended with it, needs more than a moment.
const LAST_WORDS: Duration = Duration::from_secs(2);

/// Whether more may come from a program that has ended. What it said last arrives after its end on a busy computer, and something
/// that it started and left behind may hold its pipes for ever.
#[derive(Default)]
pub struct LastWords(Option<Instant>);

impl LastWords {
    /// It said something.
    pub fn heard(&mut self) {
        self.0 = None;
    }

    /// It has ended and says nothing. `true` when that has been so for long enough.
    pub fn are_over(&mut self) -> bool {
        self.0.get_or_insert_with(Instant::now).elapsed() > LAST_WORDS
    }
}

/// What a program said before it ended.
#[derive(Debug, Clone)]
pub struct Said {
    pub ok: bool,
    pub out: String,
    pub err: String,
}

/// Runs a program that only answers something, without a window. `None` when it can't be started or takes longer than
/// `limit`. Then it is ended with everything it has started. Without a folder of its own it runs in the user's home:
/// Hex may have been started in a project, and one of rustup's stand-ins starts what the project it runs in names.
pub fn ask(command: Command, limit: Duration) -> Option<Said> {
    ask_until(command, limit, &|| false)
}

/// As [`ask`], and it is ended as well as soon as `stop` says so.
pub fn ask_until(mut command: Command, limit: Duration, stop: &dyn Fn() -> bool) -> Option<Said> {
    command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    if command.get_current_dir().is_none()
        && let Some(home) = std::env::home_dir().filter(|home| home.is_dir())
    {
        command.current_dir(home);
    }
    group(&mut command);
    let mut child = command.spawn().ok()?;
    let bound = Bound::to_hex(&child);
    let (out, err) = (read_beside(child.stdout.take()), read_beside(child.stderr.take()));
    let end = Instant::now() + limit;
    let ok = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status.success()),
            Ok(None) if !stop() && Instant::now() < end => std::thread::sleep(Duration::from_millis(10)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
        }
    };
    // Before the readers are waited for, since what the program has started may hold the pipes as well.
    drop(bound);
    let ok = ok?;
    let end = Instant::now() + LAST_WORDS;
    let text = |said: Receiver<String>| said.recv_timeout(end.saturating_duration_since(Instant::now())).ok();
    Some(Said { ok, out: text(out)?, err: text(err)? })
}

/// A program that goes on beside Hex. When this is dropped it is ended with all that it has started.
pub struct Started {
    pub child: Child,
    bound: Option<Bound>,
}

/// Lets a program begin a group of its own, for [`Bound`].
pub fn group(command: &mut Command) {
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(command, 0);
    #[cfg(not(unix))]
    let _ = command;
}

/// Starts a program that takes its time.
pub fn start(mut command: Command) -> std::io::Result<Started> {
    group(&mut command);
    let child = command.spawn()?;
    let bound = Some(Bound::to_hex(&child));
    Ok(Started { child, bound })
}

impl Started {
    /// Ends it with all that it has started.
    pub fn end(&mut self) {
        drop(self.bound.take());
        let _ = self.child.kill();
    }

    /// It has ended by itself. What it left running for the next time stays, such as the server of Gradle or MSBuild.
    pub fn let_go(mut self) {
        if let Some(bound) = self.bound.take() {
            bound.let_go();
        }
    }
}

impl Drop for Started {
    fn drop(&mut self) {
        self.end();
        let _ = self.child.wait();
    }
}

/// Reads on a thread of its own, or a program that says much on one pipe would wait for ever while the other is read.
fn read_beside(pipe: Option<impl Read + Send + 'static>) -> Receiver<String> {
    let (tell, said) = mpsc::channel();
    std::thread::spawn(move || {
        let mut all = Vec::new();
        if let Some(mut pipe) = pipe {
            let _ = pipe.read_to_end(&mut all);
        }
        let _ = tell.send(String::from_utf8_lossy(&all).into_owned());
    });
    said
}

/// Ends a program and all that it has started when this is dropped, on Windows also when Hex is gone without dropping
/// it. Elsewhere the program has to be started in a group of its own, as [`group`] does it.
#[cfg(windows)]
pub struct Bound(#[allow(dead_code)] Option<win32job::Job>);

#[cfg(windows)]
impl Bound {
    pub fn to_hex(child: &Child) -> Self {
        use std::os::windows::io::AsRawHandle;
        let mut limits = win32job::ExtendedLimitInfo::new();
        limits.limit_kill_on_job_close();
        let job = win32job::Job::create_with_limit_info(&limits).ok();
        Self(job.filter(|job| job.assign_process(child.as_raw_handle() as isize).is_ok()))
    }

    /// What it left running stays.
    pub fn let_go(self) {
        if let Some(job) = &self.0 {
            let _ = job.set_extended_limit_info(&win32job::ExtendedLimitInfo::new());
        }
    }
}

/// The number of the program, which is also that of the group it was started in.
#[cfg(not(windows))]
pub struct Bound(u32);

#[cfg(not(windows))]
impl Bound {
    pub fn to_hex(child: &Child) -> Self {
        Self(child.id())
    }

    /// What it left running stays.
    pub fn let_go(self) {
        std::mem::forget(self);
    }
}

#[cfg(not(windows))]
impl Drop for Bound {
    fn drop(&mut self) {
        let group = format!("-{}", self.0);
        let mut kill = Command::new("kill");
        kill.args(["-KILL", "--", &group]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        let _ = kill.status();
    }
}

/// Where a program really is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Real {
    Here(PathBuf),
    /// Only the stand-in of rustup is there, with what rustup says about it.
    NotInstalled(String),
    /// Only the stand-in of rustup is there, and rustup gave no answer in time.
    NoAnswer,
}

/// Where `program` really is for the project in `folder`. Waits for rustup when that hasn't been asked yet, so it isn't
/// for the thread that draws. A project may name any folder of the computer for its programs, so `folder` is only
/// given when the project is trusted.
pub fn real(program: &Path, folder: Option<&Path>) -> Real {
    match standing_in(program) {
        Ok(it) => ASKED.wait(&it, folder),
        Err(real) => real,
    }
}

/// As [`real`], but it never waits. `None` while rustup is being asked, and `wake` is called when it has answered.
pub fn real_now(program: &Path, folder: Option<&Path>, wake: Option<Arc<dyn Fn() + Send + Sync>>) -> Option<Real> {
    match standing_in(program) {
        Ok(it) => ASKED.now(&it, folder, wake),
        Err(real) => Some(real),
    }
}

/// Whether [`real_now`] still waits for rustup.
pub fn is_asking(program: &Path, folder: Option<&Path>) -> bool {
    let key = (program.to_path_buf(), folder.map(Path::to_path_buf));
    let answers = ASKED.lock();
    answers.get(&key).is_some_and(|it| it.asked.load(Ordering::Relaxed) && it.said.get().is_none())
}

/// Something may have been installed: the next question goes to rustup again, and commands that weren't there are looked for.
pub fn forget() {
    ASKED.lock().clear();
    super::places::forget();
}

/// A program of rustup's that stands in for the one of its name.
struct StandIn {
    program: PathBuf,
    rustup: PathBuf,
}

/// The stand-in that `program` is, or else where the program is.
fn standing_in(program: &Path) -> Result<StandIn, Real> {
    let Some(rustup) = rustup_of(program) else {
        return Err(Real::Here(program.to_path_buf()));
    };
    if !is_for_this_run(program) {
        return Err(Real::NotInstalled("Tests don't look for it.".to_owned()));
    }
    Ok(StandIn { program: program.to_path_buf(), rustup })
}

/// Whether a program may be asked something now. What is installed on the computer must not decide what a test finds,
/// and dozens of tests at a time would each ask. A test that is about this has programs of its own.
pub fn is_for_this_run(program: &Path) -> bool {
    !crate::profile::in_test_run() || program.starts_with(std::env::temp_dir())
}

/// The `rustup` beside a program that is only another name for it. They are links to one file or copies of it.
fn rustup_of(program: &Path) -> Option<PathBuf> {
    if program.file_stem()?.eq_ignore_ascii_case("rustup") {
        return None;
    }
    let rustup = program.with_file_name("rustup").with_extension(program.extension().unwrap_or_default());
    let size = |path: &Path| std::fs::metadata(path).ok().filter(|it| it.is_file()).map(|it| it.len());
    (size(&rustup)? == size(program)?).then_some(rustup)
}

static ASKED: LazyLock<Asked> = LazyLock::new(Asked::default);

/// The answers of rustup, by program and by the folder it was asked in. A file there or above it, or `rustup override`,
/// can choose another toolchain for each.
#[derive(Default)]
struct Asked(Mutex<HashMap<(PathBuf, Option<PathBuf>), Arc<Answer>>>);

#[derive(Default)]
struct Answer {
    said: OnceLock<(Real, Instant)>,
    /// Whether a thread was started for it.
    asked: AtomicBool,
}

impl Answer {
    fn of(&self, it: &StandIn, folder: Option<&Path>) -> Real {
        self.said.get_or_init(|| (ask_rustup(it, folder), Instant::now())).0.clone()
    }

    /// Whether rustup had no answer, and long enough ago to ask it once more.
    fn is_outdated(&self) -> bool {
        self.said.get().is_some_and(|(real, at)| *real == Real::NoAnswer && at.elapsed() >= ASKED_AGAIN)
    }
}

impl Asked {
    fn lock(&self) -> MutexGuard<'_, HashMap<(PathBuf, Option<PathBuf>), Arc<Answer>>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn answer(&self, it: &StandIn, folder: Option<&Path>) -> Arc<Answer> {
        let mut answers = self.lock();
        let answer = answers.entry((it.program.clone(), folder.map(Path::to_path_buf))).or_default();
        if answer.is_outdated() {
            *answer = Arc::default();
        }
        answer.clone()
    }

    /// Whoever comes while rustup is being asked waits for that answer.
    fn wait(&self, it: &StandIn, folder: Option<&Path>) -> Real {
        self.answer(it, folder).of(it, folder)
    }

    fn now(&self, it: &StandIn, folder: Option<&Path>, wake: Option<Arc<dyn Fn() + Send + Sync>>) -> Option<Real> {
        let answer = self.answer(it, folder);
        if let Some((real, _)) = answer.said.get() {
            return Some(real.clone());
        }
        if answer.asked.swap(true, Ordering::Relaxed) {
            return None;
        }
        let it = StandIn { program: it.program.clone(), rustup: it.rustup.clone() };
        let (folder, asks) = (folder.map(Path::to_path_buf), Arc::clone(&answer));
        let asked = std::thread::Builder::new().name("hex-rustup".to_owned()).spawn(move || {
            asks.of(&it, folder.as_deref());
            if let Some(wake) = wake {
                wake();
            }
        });
        asked.is_err().then(|| {
            answer.asked.store(false, Ordering::Relaxed);
            Real::NoAnswer
        })
    }
}

/// Asks rustup for the toolchain that the project names, and for the usual one if the project's hasn't got the part.
fn ask_rustup(it: &StandIn, project: Option<&Path>) -> Real {
    let name = it.program.file_stem().unwrap_or_default();
    let mut why = String::new();
    for folder in project.filter(|folder| folder.is_dir()).into_iter().chain(it.rustup.parent()) {
        let mut command = horizon_tooling::process::hidden(&it.rustup);
        // It would otherwise fetch the whole toolchain that a project names.
        command.arg("which").arg(name).current_dir(folder).env("RUSTUP_AUTO_INSTALL", "0");
        let Some(said) = ask(command, RUSTUP_LIMIT) else {
            return Real::NoAnswer;
        };
        let found = PathBuf::from(said.out.trim());
        if said.ok && found.is_file() {
            return Real::Here(found);
        }
        let line = said.err.lines().map(str::trim).find(|line| line.starts_with("error:"));
        why = line.map_or_else(String::new, |line| line.trim_start_matches("error:").trim().to_owned());
    }
    Real::NotInstalled(why)
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    /// A rustup of its own with a stand-in for rust-analyzer, and a project that names a toolchain in itself. The
    /// rust-analyzer of each says another version, and the project's leaves a file when it runs.
    pub struct Toolchains {
        pub folder: PathBuf,
        pub stand_in: PathBuf,
        pub project: PathBuf,
    }

    impl Toolchains {
        pub fn new(name: &str) -> Self {
            let folder = folder(name);
            let project = folder.join("project");
            for inner in ["own", "project/tools", "project/src"] {
                std::fs::create_dir_all(folder.join(inner)).unwrap();
            }
            for (file, text) in [("rust-toolchain.toml", ""), ("Cargo.toml", ""), ("src/main.rs", "fn main() {}\n")] {
                std::fs::write(project.join(file), text).unwrap();
            }
            let windows = "if not \"%~1\"==\"which\" exit /b 9\r\n\
                 if exist rust-toolchain.toml echo %~dp0project\\tools\\rust-analyzer.cmd\r\n\
                 if not exist rust-toolchain.toml echo %~dp0own\\rust-analyzer.cmd";
            let unix = "[ \"$1\" = which ] || exit 9\nat=\"$(cd \"$(dirname \"$0\")\" && pwd)\"\n\
                 if [ -e rust-toolchain.toml ]; then echo \"$at/project/tools/rust-analyzer\"; else echo \"$at/own/rust-analyzer\"; fi";
            script(&folder, "rustup", windows, unix);
            let stand_in = script(&folder, "rust-analyzer", windows, unix);
            script(&folder.join("own"), "rust-analyzer", "echo rust-analyzer 1.2.3", "echo rust-analyzer 1.2.3");
            script(
                &project.join("tools"),
                "rust-analyzer",
                "echo started > \"%~dp0started\"\r\necho rust-analyzer 9.9.9",
                "echo started > \"$(dirname \"$0\")/started\"\necho rust-analyzer 9.9.9",
            );
            Self { folder, stand_in, project }
        }

        pub fn projects_ran(&self) -> bool {
            self.project.join("tools/started").exists()
        }
    }

    impl Drop for Toolchains {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.folder);
        }
    }

    fn folder(name: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("hex-programs-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        folder
    }

    /// A script that runs `windows` or `unix`.
    fn script(folder: &Path, name: &str, windows: &str, unix: &str) -> PathBuf {
        let path = folder.join(if cfg!(windows) { format!("{name}.cmd") } else { name.to_owned() });
        let text = if cfg!(windows) { format!("@echo off\r\n{windows}\r\n") } else { format!("#!/bin/sh\n{unix}\n") };
        std::fs::write(&path, text).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        path
    }

    #[test]
    fn a_program_is_a_stand_in_only_beside_a_rustup_of_its_size() {
        let folder = folder("stand-in");
        let at = |name: &str| folder.join(format!("{name}{}", std::env::consts::EXE_SUFFIX));
        std::fs::write(at("rust-analyzer"), "the same").unwrap();
        assert_eq!(rustup_of(&at("rust-analyzer")), None, "no rustup is beside it");
        std::fs::write(at("rustup"), "the same").unwrap();
        std::fs::write(at("clangd"), "another program").unwrap();
        assert_eq!(rustup_of(&at("rust-analyzer")), Some(at("rustup")));
        assert_eq!(rustup_of(&at("clangd")), None);
        assert_eq!(rustup_of(&at("rustup")), None, "rustup stands in for nothing");
        assert_eq!(real(&at("clangd"), None), Real::Here(at("clangd")));
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn tests_never_ask_the_rustup_of_this_computer() {
        let outside = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
        assert!(!outside.starts_with(std::env::temp_dir()));
        assert_eq!(standing_in(&outside).err(), Some(Real::Here(outside)), "it is no stand-in");
        let home = std::env::home_dir().expect("a home");
        let real_one = home.join(".cargo/bin").join(format!("rust-analyzer{}", std::env::consts::EXE_SUFFIX));
        if rustup_of(&real_one).is_some() {
            assert!(matches!(standing_in(&real_one), Err(Real::NotInstalled(_))));
        }
    }

    /// Eight at a time and one after them, and rustup, which notes each question, is asked once. After that the
    /// project's own toolchain is asked first and the usual one after it.
    #[test]
    fn rustup_is_asked_once_and_again_only_when_something_may_have_been_installed() {
        let folder = folder("once");
        let rustup = script(
            &folder,
            "rustup",
            "echo %CD% >> \"%~dp0asked\"\r\necho error: 'rust-analyzer' is not installed 1>&2\r\nexit /b 1",
            "pwd >> \"$(dirname \"$0\")/asked\"\necho \"error: 'rust-analyzer' is not installed\" >&2\nexit 1",
        );
        let times = || std::fs::read_to_string(folder.join("asked")).unwrap_or_default().lines().count();
        let it = StandIn { program: folder.join("rust-analyzer"), rustup };
        let asked = Asked::default();
        let missing = Real::NotInstalled("'rust-analyzer' is not installed".to_owned());
        std::thread::scope(|scope| {
            let all: Vec<_> = (0..8).map(|_| scope.spawn(|| asked.wait(&it, None))).collect();
            for one in all {
                assert_eq!(one.join().unwrap(), missing);
            }
        });
        assert_eq!(asked.now(&it, None, None), Some(missing.clone()));
        assert_eq!(times(), 1);

        let project = folder.join("project");
        std::fs::create_dir_all(&project).unwrap();
        assert_eq!(asked.wait(&it, Some(&project)), missing);
        assert_eq!(times(), 3, "the project's toolchain and then the usual one");
        assert_eq!(asked.wait(&it, Some(&project)), missing);
        assert_eq!(times(), 3);

        asked.lock().clear();
        assert_eq!(asked.wait(&it, None), missing);
        assert_eq!(times(), 4);

        // Having had no time to answer counts for a while only, or every file opened would ask, and none ever again.
        let set = |ago: Duration| {
            let late = Answer { said: (Real::NoAnswer, Instant::now().checked_sub(ago).unwrap()).into(), asked: true.into() };
            asked.lock().insert((it.program.clone(), None), Arc::new(late));
        };
        set(Duration::ZERO);
        assert_eq!((asked.now(&it, None, None), times()), (Some(Real::NoAnswer), 4));
        set(ASKED_AGAIN);
        assert_eq!((asked.wait(&it, None), times()), (missing, 5));
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn the_program_rustup_names_is_the_real_one_and_the_window_is_woken_for_it() {
        let folder = folder("real");
        let there = folder.join("there");
        std::fs::write(&there, "").unwrap();
        let path = there.display();
        let rustup = script(&folder, "rustup", &format!("echo {path}"), &format!("echo '{path}'"));
        let it = StandIn { program: folder.join("rust-analyzer"), rustup };
        let asked = Asked::default();
        let (woken, wakes) = std::sync::mpsc::channel();
        let wake: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
            let _ = woken.send(());
        });
        assert_eq!(asked.now(&it, None, Some(wake)), None, "it doesn't wait");
        wakes.recv_timeout(Duration::from_secs(20)).expect("the window is woken");
        assert_eq!(asked.now(&it, None, None), Some(Real::Here(there)));
        let _ = std::fs::remove_dir_all(&folder);
    }

    /// The script starts another program, which writes into `held` for a minute.
    #[test]
    fn what_takes_too_long_is_ended_with_all_that_it_started() {
        let folder = folder("limit");
        let held = folder.join("held");
        let slow = script(
            &folder,
            "slow",
            "ping -n 60 127.0.0.1 > \"%~dp0held\"",
            "(while true; do echo x >> \"$(dirname \"$0\")/held\"; sleep 0.05; done) &\nwait",
        );
        let begun = Instant::now();
        let mut command = horizon_tooling::process::hidden(&slow);
        command.current_dir(&folder);
        let started = || held.exists();
        assert!(ask_until(command, Duration::from_secs(40), &started).is_none());
        assert!(begun.elapsed() < Duration::from_secs(30), "it ends when it is told to");
        let end = Instant::now() + Duration::from_secs(10);
        // Windows lets nobody delete a file that a running program holds, elsewhere the file stops growing.
        let is_over = || {
            if cfg!(windows) {
                return std::fs::remove_file(&held).is_ok();
            }
            let size = || std::fs::metadata(&held).map(|it| it.len()).ok();
            let before = size();
            std::thread::sleep(Duration::from_millis(300));
            before == size()
        };
        while !is_over() {
            assert!(Instant::now() < end, "what it started still runs");
            std::thread::sleep(Duration::from_millis(20));
        }
        let mut command = horizon_tooling::process::hidden(&slow);
        command.current_dir(&folder);
        let begun = Instant::now();
        assert!(ask(command, Duration::from_millis(300)).is_none());
        assert!(begun.elapsed() < Duration::from_secs(20), "the limit ends it");
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn both_pipes_are_read_however_much_is_said() {
        let folder = folder("much");
        // Twice as much in each as a pipe holds, in few lines, since a busy machine takes long for every one of them.
        let (out, err) = ("out ".repeat(64), "err ".repeat(64));
        let much = script(
            &folder,
            "much",
            &format!("for /L %%i in (1,1,500) do (\r\necho {out}\r\necho {err}1>&2\r\n)\r\nexit /b 3"),
            &format!("i=0\nwhile [ $i -lt 500 ]; do echo {out}; echo {err}>&2; i=$((i+1)); done\nexit 3"),
        );
        let said = ask(horizon_tooling::process::hidden(&much), Duration::from_secs(60)).expect("it ends");
        assert!(!said.ok);
        assert_eq!((said.out.lines().count(), said.err.lines().count()), (500, 500));
        let _ = std::fs::remove_dir_all(&folder);
    }
}
