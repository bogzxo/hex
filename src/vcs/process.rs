//! Safe, non-credential `git` subprocess runner (port of C# `Hex.Core.Git.GitProcess`).
//!
//! Never prompts for credentials, editors, or interactive input: every invocation disables
//! terminal prompts, credential helpers, optional index locks, and editors. Network auth flows
//! are intentionally excluded from this module.

use std::cell::RefCell;
use std::io::{Read, Write};
use std::path::Path;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use super::guard;

/// Default timeout matching C# `GitProcess.Patience`.
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(30);

/// Patience for anything that goes over the network: a big fetch on a slow line takes as long as
/// it takes (C# `GitRepository.Network`).
pub const NETWORK_TIMEOUT: Duration = Duration::from_secs(300);

/// Reason returned when Git integration is turned off in Hex.
pub const DISABLED_REASON: &str = "Git support is turned off in Hex.";

/// Reason returned for a `git` that was ended because Hex is closing.
pub const CANCELLED_REASON: &str = "Hex is closing.";

static ENABLED: AtomicBool = AtomicBool::new(true);

thread_local! {
    /// Ends the `git` this thread waits for once it is set. `None` while what runs must finish.
    static CANCEL: RefCell<Option<Arc<AtomicBool>>> = const { RefCell::new(None) };
}

#[cfg(test)]
thread_local! {
    /// How many programs this thread has started here.
    pub(super) static STARTED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Lets `flag` end every `git` this thread runs from now on: a running one is killed and the next
/// ones are not started. `None` lets them run to their end, which anything that writes needs.
pub(super) fn cancel_with(flag: Option<Arc<AtomicBool>>) {
    CANCEL.with(|cancel| *cancel.borrow_mut() = flag);
}

fn cancelled() -> bool {
    CANCEL.with(|cancel| {
        cancel
            .borrow()
            .as_ref()
            .is_some_and(|flag| flag.load(Ordering::Acquire))
    })
}

/// Output of a completed `git` process.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GitResult {
    pub exit: i32,
    pub output: String,
    pub error: String,
}

impl GitResult {
    #[must_use]
    pub fn ok(&self) -> bool {
        self.exit == 0
    }

    /// First non-empty line of stderr (or stdout when stderr is empty), for status bars and cards.
    #[must_use]
    pub fn why(&self) -> String {
        let raw = if !self.error.is_empty() {
            self.error.as_str()
        } else {
            self.output.as_str()
        };
        let trimmed = raw.trim();
        match trimmed.find('\n') {
            Some(nl) => trimmed[..nl].trim_end().to_owned(),
            None => trimmed.to_owned(),
        }
    }

    /// Full trimmed error text (stderr if non-empty, otherwise stdout).
    #[must_use]
    pub fn said(&self) -> String {
        let err = self.error.trim();
        if !err.is_empty() {
            err.to_owned()
        } else {
            self.output.trim().to_owned()
        }
    }

    #[must_use]
    pub fn failure(message: impl Into<String>) -> Self {
        Self {
            exit: -1,
            output: String::new(),
            error: message.into(),
        }
    }
}

/// Whether Git subprocess execution is currently enabled.
#[must_use]
pub fn is_enabled() -> bool {
    ENABLED.load(Ordering::Acquire)
}

/// Enables or disables Git subprocess execution globally.
pub fn set_enabled(value: bool) {
    ENABLED.store(value, Ordering::Release);
}

/// Validates a branch, tag, or revision name before passing it to `git`.
///
/// Mirrors C# `GitRepository.InvalidRef`, rejecting empty names, leading `-`, NUL bytes,
/// and ASCII control characters.
pub fn validate_ref(value: &str) -> Result<(), String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Err("Ref name cannot be empty.".to_owned());
    }
    if trimmed.starts_with('-') || value.contains('\0') || value.chars().any(char::is_control) {
        return Err(format!("Invalid ref name '{value}'."));
    }
    Ok(())
}

/// Probes whether `git` is available on `PATH` (only call from a background worker). Once it was there, it isn't started
/// again for this. Without one the next window looks again, since somebody may have installed it by then.
#[must_use]
pub fn probe_installed() -> bool {
    static WAS_THERE: AtomicBool = AtomicBool::new(false);
    if !is_enabled() {
        return false;
    }
    if WAS_THERE.load(Ordering::Relaxed) {
        return true;
    }
    let cwd = std::env::current_dir().unwrap_or_else(|_| Path::new(".").to_path_buf());
    let is_there = run(&cwd, &["--version"], None, Duration::from_secs(10)).ok();
    WAS_THERE.store(is_there, Ordering::Relaxed);
    is_there
}

/// Runs `git` in `folder` with `arguments`, optional UTF-8 `stdin`, and a hard timeout.
///
/// Never panics or prompts for credentials/input. A missing binary, disabled integration, or
/// timeout returns `GitResult { exit: -1, .. }` with the reason in `error`.
pub fn run(folder: &Path, arguments: &[&str], input: Option<&str>, timeout: Duration) -> GitResult {
    run_env(folder, arguments, input, timeout, &[])
}

/// Like [`run`], with bytes to read that may be in any encoding.
pub fn run_on(folder: &Path, arguments: &[&str], input: &[u8], timeout: Duration) -> GitResult {
    run_with(folder, arguments, Some(input), timeout, &[])
}

/// Like [`run`], with `environment` set after the defaults (it wins over them). Continuing a
/// rebase or cherry-pick needs `GIT_EDITOR=true`: `GIT_EDITOR` outranks `-c core.editor`, so the
/// default `GIT_EDITOR=false` would make git fail asking for a message it already has.
pub fn run_env(
    folder: &Path,
    arguments: &[&str],
    input: Option<&str>,
    timeout: Duration,
    environment: &[(&str, &str)],
) -> GitResult {
    run_with(folder, arguments, input.map(str::as_bytes), timeout, environment)
}

fn run_with(
    folder: &Path,
    arguments: &[&str],
    input: Option<&[u8]>,
    timeout: Duration,
    environment: &[(&str, &str)],
) -> GitResult {
    if !is_enabled() {
        return GitResult::failure(DISABLED_REASON);
    }
    if cancelled() {
        return GitResult::failure(CANCELLED_REASON);
    }

    let mut cmd = horizon_tooling::process::hidden("git");
    cmd.current_dir(folder)
        .arg("-c")
        .arg("core.quotepath=false")
        .arg("-c")
        .arg("credential.interactive=false");
    if let Err(why) = guard::give(&mut cmd, folder, arguments) {
        return GitResult::failure(why);
    }
    cmd.env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_ASKPASS", "")
        .env("GCM_INTERACTIVE", "never")
        .env("GIT_EDITOR", "false")
        .env("GIT_SEQUENCE_EDITOR", "false")
        .env("LC_ALL", "C")
        .envs(environment.iter().copied());
    match finish(cmd, arguments, input, timeout) {
        Ok((exit, output, error)) => {
            GitResult { exit, output: decode_utf8_no_bom(output), error: decode_utf8_no_bom(error) }
        }
        Err(why) => GitResult::failure(why),
    }
}

/// Runs `cmd` to its end, or until the time is up or Hex closes. The exit code, stdout and stderr.
pub(super) fn finish(
    mut cmd: std::process::Command,
    arguments: &[&str],
    input: Option<&[u8]>,
    timeout: Duration,
) -> Result<(i32, Vec<u8>, Vec<u8>), String> {
    cmd.stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() });
    #[cfg(test)]
    STARTED.set(STARTED.get() + 1);
    let mut child = cmd.spawn().map_err(|error| error.to_string())?;
    // Both readers let go of this at the end, which is when the program ends.
    let (still_reads, ended) = mpsc::channel::<()>();
    let stdout_handle = child.stdout.take().map(|stream| spawn_reader(stream, still_reads.clone()));
    let stderr_handle = child.stderr.take().map(|stream| spawn_reader(stream, still_reads));
    let stdin_handle = input.map(|bytes| {
        let bytes = bytes.to_vec();
        let mut stdin = child.stdin.take();
        thread::spawn(move || {
            if let Some(mut pipe) = stdin.take() {
                let _ = pipe.write_all(&bytes);
                let _ = pipe.flush();
            }
        })
    });

    let deadline = Instant::now() + timeout;
    let exit_code = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status.code().unwrap_or(-1)),
            Ok(None) => {
                if cancelled() {
                    // The pipes are not read to their end: a helper of git's may still hold them.
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(CANCELLED_REASON.to_owned());
                }
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    break None;
                }
                if ended.recv_timeout(Duration::from_millis(10)) == Err(RecvTimeoutError::Disconnected) {
                    thread::sleep(Duration::from_millis(1));
                }
            }
            Err(err) => {
                let _ = child.kill();
                let _ = child.wait();
                join_stdin(stdin_handle);
                let _ = join_reader(stdout_handle);
                let _ = join_reader(stderr_handle);
                return Err(err.to_string());
            }
        }
    };

    join_stdin(stdin_handle);
    let stdout = join_reader(stdout_handle);
    let stderr = join_reader(stderr_handle);

    match exit_code {
        Some(exit) => Ok((exit, stdout, stderr)),
        None => Err(format!(
            "git {} took longer than {} seconds",
            arguments.join(" "),
            timeout.as_secs()
        )),
    }
}

/// Runs `git` with owned `String` arguments.
pub fn run_owned(
    folder: &Path,
    arguments: &[String],
    input: Option<&str>,
    timeout: Duration,
) -> GitResult {
    let refs: Vec<&str> = arguments.iter().map(String::as_str).collect();
    run(folder, &refs, input, timeout)
}

/// Runs `git` and returns raw stdout bytes (used for reading Git blobs without UTF-8 loss).
pub fn run_bytes(folder: &Path, arguments: &[&str], timeout: Duration) -> Result<Vec<u8>, String> {
    bytes_of(folder, arguments, None, timeout)
}

/// Like [`run_bytes`], with something to read, such as the numbers of many blobs.
pub fn run_bytes_on(folder: &Path, arguments: &[&str], input: &[u8], timeout: Duration) -> Result<Vec<u8>, String> {
    bytes_of(folder, arguments, Some(input), timeout)
}

fn bytes_of(folder: &Path, arguments: &[&str], input: Option<&[u8]>, timeout: Duration) -> Result<Vec<u8>, String> {
    if !is_enabled() {
        return Err(DISABLED_REASON.to_owned());
    }
    if cancelled() {
        return Err(CANCELLED_REASON.to_owned());
    }
    let mut cmd = horizon_tooling::process::hidden("git");
    cmd.current_dir(folder)
        .arg("-c")
        .arg("core.quotepath=false")
        .arg("-c")
        .arg("credential.interactive=false");
    guard::give(&mut cmd, folder, arguments)?;
    cmd.env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_ASKPASS", "")
        .env("GCM_INTERACTIVE", "never")
        .env("GIT_EDITOR", "false")
        .env("GIT_SEQUENCE_EDITOR", "false")
        .env("LC_ALL", "C");
    match finish(cmd, arguments, input, timeout)? {
        (0, stdout, _) => Ok(stdout),
        (_, _, stderr) => Err(decode_utf8_no_bom(stderr).trim().to_owned()),
    }
}

fn spawn_reader<R: Read + Send + 'static>(mut stream: R, still_reads: Sender<()>) -> thread::JoinHandle<Vec<u8>> {
    thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = stream.read_to_end(&mut buf);
        drop(still_reads);
        buf
    })
}

fn join_reader(handle: Option<thread::JoinHandle<Vec<u8>>>) -> Vec<u8> {
    handle.and_then(|h| h.join().ok()).unwrap_or_default()
}

fn join_stdin(handle: Option<thread::JoinHandle<()>>) {
    if let Some(h) = handle {
        let _ = h.join();
    }
}

fn decode_utf8_no_bom(bytes: Vec<u8>) -> String {
    let body = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(&bytes);
    match std::str::from_utf8(body) {
        Ok(valid) => valid.to_owned(),
        Err(_) => String::from_utf8_lossy(body).into_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_set_flag_starts_no_git_on_its_own_thread_only() {
        let flag = Arc::new(AtomicBool::new(false));
        cancel_with(Some(Arc::clone(&flag)));
        assert!(!cancelled());
        flag.store(true, Ordering::Release);
        assert!(cancelled());
        assert!(!thread::spawn(cancelled).join().expect("the thread ends"));

        let folder = std::env::temp_dir();
        let said = run(&folder, &["--version"], None, DEFAULT_TIMEOUT);
        assert!(!said.ok());
        assert!(run_bytes(&folder, &["--version"], DEFAULT_TIMEOUT).is_err());

        // What writes is never cut short, whatever the flag says.
        cancel_with(None);
        assert!(!cancelled());
    }
}
