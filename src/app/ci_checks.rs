//! What the checks of a pull request say, for the status bar. GitHub's own program `gh` is asked beside the window.
//!
//! It asks the internet, so it may take any time. At most one runs at a time, it is ended when it takes too long, and
//! with Hex, also when Hex itself is ended from outside. A project that isn't on GitHub is never asked about.

use std::ffi::OsString;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::{Duration, Instant};

pub(super) struct CiChecks {
    /// `None` asks nobody, as in tests, which must neither depend on the internet nor load it.
    program: Option<OsString>,
    /// How long an answer may take.
    limit: Duration,
    /// From one question to the next one.
    every: Duration,
    asked: Option<Asked>,
    last: Option<(PathBuf, Instant)>,
    summary: String,
    /// How many programs were started.
    started: Arc<AtomicUsize>,
}

struct Asked {
    stop: Arc<AtomicBool>,
    answer: Receiver<String>,
}

impl Drop for Asked {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

impl Drop for CiChecks {
    /// The program is ended a moment after it was told so. Hex may be about to end, and its threads end with it.
    fn drop(&mut self) {
        let Some(asked) = &self.asked else { return };
        asked.stop.store(true, Ordering::Relaxed);
        let _ = asked.answer.recv_timeout(Duration::from_millis(200));
    }
}

impl Default for CiChecks {
    fn default() -> Self {
        Self {
            program: (!cfg!(test)).then(|| "gh".into()),
            limit: Duration::from_secs(10),
            every: Duration::from_secs(90),
            asked: None,
            last: None,
            summary: String::new(),
            started: Arc::default(),
        }
    }
}

impl CiChecks {
    /// What is known about the project in `root`, as in `6/6 CI`. Empty when there is nothing to say. Asks again now
    /// and then, and never waits for the answer.
    pub(super) fn summary(&mut self, root: Option<&Path>) -> &str {
        if self.last.as_ref().map(|(known, _)| &**known) != root {
            // The answer would be about another project.
            (self.asked, self.last) = (None, None);
            self.summary.clear();
        }
        match self.asked.as_ref().map(|asked| asked.answer.try_recv()) {
            Some(Ok(summary)) => (self.summary, self.asked) = (summary, None),
            Some(Err(TryRecvError::Disconnected)) => self.asked = None,
            Some(Err(TryRecvError::Empty)) | None => {}
        }
        let due = self.last.as_ref().is_none_or(|(_, at)| at.elapsed() >= self.every);
        if let (true, None, Some(root), Some(program)) = (due, &self.asked, root, &self.program) {
            self.last = Some((root.to_owned(), Instant::now()));
            let (answer, answers) = channel();
            let stop = Arc::new(AtomicBool::new(false));
            let (root, program, limit) = (root.to_owned(), program.clone(), self.limit);
            let (stopped, started) = (stop.clone(), self.started.clone());
            let ask = move || {
                if is_on_github(&root) && !stopped.load(Ordering::Relaxed) {
                    let body = ask(&program, &root, limit, &stopped, &started);
                    let _ = answer.send(body.and_then(|body| summed_up(&body)).unwrap_or_default());
                }
            };
            if std::thread::Builder::new().name("pull request checks".into()).spawn(ask).is_ok() {
                self.asked = Some(Asked { stop, answer: answers });
            }
        }
        &self.summary
    }
}

/// Whether one of the repository's remotes is on a GitHub server.
fn is_on_github(root: &Path) -> bool {
    let urls = ["config", "--get-regexp", r"^remote\..*\.url$"];
    let said = crate::vcs::process::run(root, &urls, None, Duration::from_secs(5));
    said.ok() && said.output.lines().filter_map(|line| line.split_once(' ')).any(|(_, url)| is_github(url))
}

/// `https://github.com/a/b`, `git@github.com:a/b` and `ssh://git@github.mine.com/a/b`, but no folder or path that has
/// the word in it.
fn is_github(url: &str) -> bool {
    let host = match url.split_once("://") {
        // A name and a password may stand before the host, and a port behind it.
        Some((_, rest)) => {
            let server = rest.split('/').next().unwrap_or_default();
            server.rsplit('@').next().unwrap_or_default().split(':').next().unwrap_or_default()
        }
        None => url.split_once(':').map_or("", |(server, _)| server.rsplit('@').next().unwrap_or_default()),
    };
    let host = host.to_ascii_lowercase();
    host.split('.').any(|part| part == "github") && !host.contains(['/', '\\'])
}

/// The program's answer, or `None` when it has none in time. Whatever it started itself is ended with it.
fn ask(program: &OsString, root: &Path, limit: Duration, stop: &AtomicBool, started: &AtomicUsize) -> Option<String> {
    let mut command = horizon_tooling::process::hidden(program);
    command.args(["pr", "checks", "--json", "state"]).current_dir(root);
    // It would otherwise ask for a login or for a newer version of itself.
    command.env("GH_PROMPT_DISABLED", "1").env("GH_NO_UPDATE_NOTIFIER", "1");
    let mut child = command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
    started.fetch_add(1, Ordering::Relaxed);
    let bound = Bound::to_hex(&child);
    let mut pipe = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut body = String::new();
        pipe.read_to_string(&mut body).map(|_| body).ok()
    });
    let end = Instant::now() + limit;
    let done = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status.success(),
            Ok(None) if !stop.load(Ordering::Relaxed) && Instant::now() < end => {
                std::thread::sleep(Duration::from_millis(20));
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                break false;
            }
        }
    };
    // Before the reader is waited for, since what the program has started may hold the pipe as well.
    drop(bound);
    if done { reader.join().ok().flatten() } else { None }
}

/// Ends a program and all that it has started when this is dropped, and also when Hex is gone without dropping it.
#[cfg(windows)]
struct Bound(#[allow(dead_code)] Option<win32job::Job>);

#[cfg(windows)]
impl Bound {
    fn to_hex(child: &Child) -> Self {
        use std::os::windows::io::AsRawHandle;
        let mut limits = win32job::ExtendedLimitInfo::new();
        limits.limit_kill_on_job_close();
        let job = win32job::Job::create_with_limit_info(&limits).ok();
        Self(job.filter(|job| job.assign_process(child.as_raw_handle() as isize).is_ok()))
    }
}

#[cfg(not(windows))]
struct Bound;

#[cfg(not(windows))]
impl Bound {
    fn to_hex(_: &Child) -> Self {
        Self
    }
}

/// Reads the answer of `gh pr checks --json state` as `"N/M CI"`.
fn summed_up(body: &str) -> Option<String> {
    let total = body.matches("\"state\"").count();
    let passed = body.matches("\"SUCCESS\"").count() + body.matches("\"SKIPPED\"").count();
    (total > 0).then(|| format!("{passed}/{total} CI"))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A repository with a remote, and a program beside it that stands in for `gh`: with `slow` it takes a minute and
    /// holds the file `held` open for as long, otherwise it answers at once.
    fn project(name: &str, remote: &str, slow: bool) -> (PathBuf, CiChecks) {
        let folder = std::env::temp_dir().join(format!("hex-ci-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        for arguments in [&["init", "-q"][..], &["remote", "add", "origin", remote][..]] {
            let done = std::process::Command::new("git").args(arguments).current_dir(&folder).status().unwrap();
            assert!(done.success());
        }
        let answer = "[{\"state\":\"SUCCESS\"},{\"state\":\"FAILURE\"},{\"state\":\"SKIPPED\"}]";
        let program = folder.join(if cfg!(windows) { "stands-in.cmd" } else { "stands-in" });
        let text = match (cfg!(windows), slow) {
            (true, true) => "@ping -n 60 127.0.0.1 > held\r\n".to_owned(),
            (true, false) => format!("@echo {answer}\r\n"),
            (false, true) => "#!/bin/sh\nexec sleep 60 > held\n".to_owned(),
            (false, false) => format!("#!/bin/sh\necho '{answer}'\n"),
        };
        std::fs::write(&program, text).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let mut checks = CiChecks::default();
        (checks.program, checks.every) = (Some(program.into()), Duration::ZERO);
        (folder, checks)
    }

    fn until(what: &str, mut done: impl FnMut() -> bool) {
        let end = Instant::now() + Duration::from_secs(20);
        while !done() {
            assert!(Instant::now() < end, "{what}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// Windows lets nobody delete a file that a running program holds.
    fn is_over(folder: &Path) -> bool {
        !cfg!(windows) || std::fs::remove_file(folder.join("held")).is_ok()
    }

    #[test]
    fn tests_never_ask_the_real_program() {
        assert_eq!(CiChecks::default().program, None);
    }

    #[test]
    fn one_program_runs_at_a_time_and_ends_with_its_limit_and_with_hex() {
        let (folder, mut checks) = project("slow", "https://github.com/a/b.git", true);
        checks.limit = Duration::from_millis(600);
        let started = checks.started.clone();
        let count = || started.load(Ordering::Relaxed);
        until("the first one starts", || {
            checks.summary(Some(&folder));
            count() == 1
        });
        for _ in 0..40 {
            assert_eq!(checks.summary(Some(&folder)), "");
            assert_eq!(count(), 1, "the first one still runs");
        }
        // The next one is only there because the first one was ended long before its minute.
        until("the limit ends the first one", || {
            checks.summary(Some(&folder));
            count() == 2
        });
        checks.limit = Duration::from_secs(60);
        until("a third one that may take long", || {
            checks.summary(Some(&folder));
            count() == 3
        });
        // The two before it left their `held` behind, so on Windows only the hold tells that it runs.
        until("it runs", || match cfg!(windows) {
            true => folder.join("held").exists() && !is_over(&folder),
            false => folder.join("held").exists(),
        });
        drop(checks);
        until("it ends with Hex, and so does what it started", || is_over(&folder));
        assert_eq!(count(), 3);
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn another_project_ends_the_question_about_the_last_one() {
        let (folder, mut checks) = project("left", "git@github.com:a/b.git", true);
        until("it starts", || {
            checks.summary(Some(&folder));
            checks.started.load(Ordering::Relaxed) == 1 && folder.join("held").exists()
        });
        assert_eq!(checks.summary(None), "");
        until("it has ended", || is_over(&folder));
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn the_answer_is_summed_up_and_not_asked_for_again_at_once() {
        let (folder, mut checks) = project("quick", "https://github.com/a/b.git", false);
        checks.every = Duration::from_secs(90);
        until("an answer", || checks.summary(Some(&folder)) == "2/3 CI");
        for _ in 0..20 {
            assert_eq!(checks.summary(Some(&folder)), "2/3 CI");
        }
        assert_eq!(checks.started.load(Ordering::Relaxed), 1);
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn a_project_that_is_not_on_github_is_not_asked_about() {
        let (folder, mut checks) = project("elsewhere", "https://gitlab.com/github/b.git", false);
        for _ in 0..5 {
            checks.summary(Some(&folder));
            until("the look at the remotes", || {
                checks.asked.as_ref().is_none_or(|asked| asked.answer.try_recv() == Err(TryRecvError::Disconnected))
            });
        }
        assert_eq!(checks.started.load(Ordering::Relaxed), 0);
        let _ = std::fs::remove_dir_all(&folder);

        for url in ["https://github.com/a/b", "git@github.com:a/b.git", "ssh://git@github.com:22/a/b", "https://u:t@github.mine.org/a"] {
            assert!(is_github(url), "{url}");
        }
        for url in ["C:/github/a", "/srv/github.com/a", "../github", "https://codeberg.org/github.com/a", "git@notgithub.com:a/b", ""] {
            assert!(!is_github(url), "{url}");
        }
    }
}
