//! A start from the Finder or the Dock of a Mac. The system gives a program there four folders of its own to look for
//! others in and `/` to work in. What a person has installed is only known to their shell, so git with its hooks,
//! rust-analyzer with its cargo and every tool of theirs would be missing.
//!
//! The shell is asked for its `PATH` and the program begins once more in its own place, with that and the home folder.
//! An interactive shell can take a second to say it, so the answer is kept for the next start and asked for again in
//! the background.

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// What the system gives, and what is found without anybody saying so.
const BARE: [&str; 4] = ["/usr/bin", "/bin", "/usr/sbin", "/sbin"];
const USUAL: [&str; 3] = ["/opt/homebrew/bin", "/opt/homebrew/sbin", "/usr/local/bin"];
const USUAL_AT_HOME: [&str; 2] = [".cargo/bin", ".local/bin"];
const KEPT: &str = "shell_path";
/// Tells the program that began again to ask the shell for the next time.
const ASK: &str = "HEX_ASK_SHELL_PATH";
/// The first start waits as long as this. Without an answer it makes do with the usual folders.
const PATIENCE: Duration = Duration::from_secs(2);
/// The shell's own files may print something as well.
const MARK: &str = "--hex-path--";

/// Whether these are the system's folders and no others.
fn is_bare(path: &OsStr) -> bool {
    std::env::split_paths(path).all(|folder| BARE.iter().any(|bare| folder == Path::new(bare)))
}

/// What stands between the two marks in what the shell printed, if it is a list of folders.
fn answer_in(printed: &str) -> Option<String> {
    let mut parts = printed.split(MARK).skip(1);
    let path = parts.next()?.trim();
    // Without the second mark there is more to come.
    parts.next()?;
    (path.starts_with('/') && !path.contains('\n')).then(|| path.to_owned())
}

/// `path` with the usual folders after it, those that are there.
fn completed(path: Option<String>, home: Option<&Path>) -> OsString {
    let known = path.unwrap_or_default();
    let mut folders: Vec<PathBuf> = std::env::split_paths(&known).filter(|f| !f.as_os_str().is_empty()).collect();
    let at_home = home.into_iter().flat_map(|home| USUAL_AT_HOME.iter().map(|folder| home.join(folder)));
    let usual = USUAL.iter().map(PathBuf::from).chain(at_home).filter(|folder| folder.is_dir());
    for folder in usual.chain(BARE.iter().map(PathBuf::from)) {
        if !folders.contains(&folder) {
            folders.push(folder);
        }
    }
    std::env::join_paths(folders).unwrap_or_default()
}

/// Asks an interactive login shell, as a terminal window would start one.
fn ask(shell: &OsStr, patience: Duration) -> Option<String> {
    let mut child = Command::new(shell)
        .args(["-l", "-i", "-c"])
        .arg(format!("echo {MARK}; /usr/bin/printenv PATH; echo {MARK}"))
        .env("PATH", BARE.join(":"))
        .env_remove(ASK)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut out = child.stdout.take()?;
    let (tell, told) = std::sync::mpsc::channel();
    // Something its files left running can hold the pipe open, so the marks are waited for and not its end.
    std::thread::spawn(move || {
        use std::io::Read;
        let (mut printed, mut piece) = (Vec::new(), [0; 4096]);
        while let Ok(read @ 1..) = out.read(&mut piece) {
            printed.extend_from_slice(&piece[..read]);
            if let Some(path) = answer_in(&String::from_utf8_lossy(&printed)) {
                let _ = tell.send(path);
                return;
            }
        }
    });
    let answer = told.recv_timeout(patience).ok();
    let since = Instant::now();
    while answer.is_some() && since.elapsed() < Duration::from_millis(200) {
        if matches!(child.try_wait(), Ok(Some(_))) {
            return answer;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    let _ = child.kill();
    let _ = child.wait();
    answer
}

fn shell() -> OsString {
    std::env::var_os("SHELL").filter(|shell| !shell.is_empty()).unwrap_or_else(|| "/bin/zsh".into())
}

fn keep(file: &Path, path: &str) {
    if std::fs::read_to_string(file).is_ok_and(|kept| kept == path) {
        return;
    }
    if let Some(folder) = file.parent() {
        let _ = std::fs::create_dir_all(folder);
    }
    let _ = std::fs::write(file, path);
}

/// To be called first of all. Comes back when there was nothing to put right, and in the program that began again.
pub fn put_right() {
    if !cfg!(target_os = "macos") {
        return;
    }
    let file = crate::app::data_root_dir().map(|root| root.join(KEPT));
    if std::env::var_os(ASK).is_some() {
        std::thread::spawn(move || {
            if let (Some(file), Some(path)) = (file, ask(&shell(), Duration::from_secs(20))) {
                keep(&file, &path);
            }
        });
        return;
    }
    if !std::env::var_os("PATH").is_none_or(|path| is_bare(&path)) {
        return;
    }
    let kept = file.as_ref().and_then(|file| std::fs::read_to_string(file).ok()).filter(|path| path.starts_with('/'));
    let path = kept.or_else(|| {
        let path = ask(&shell(), PATIENCE)?;
        if let Some(file) = &file {
            keep(file, &path);
        }
        Some(path)
    });
    let home = std::env::var_os("HOME").map(PathBuf::from).filter(|home| home.is_dir());
    let path = completed(path, home.as_deref());
    if is_bare(&path) {
        return;
    }
    let Ok(program) = std::env::current_exe() else {
        return;
    };
    let mut again = Command::new(program);
    again.args(std::env::args_os().skip(1)).env("PATH", path).env(ASK, "1");
    if let Some(home) = home.filter(|_| std::env::current_dir().is_ok_and(|folder| folder == Path::new("/"))) {
        again.current_dir(home);
    }
    // Only comes back when it couldn't, and then Hex runs as it was started.
    #[cfg(unix)]
    drop(std::os::unix::process::CommandExt::exec(&mut again));
    #[cfg(not(unix))]
    drop(again);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_the_finder_gives_is_known_from_what_a_terminal_gives() {
        if cfg!(windows) {
            return;
        }
        assert!(is_bare(OsStr::new("/usr/bin:/bin:/usr/sbin:/sbin")));
        assert!(!is_bare(OsStr::new("/opt/homebrew/bin:/usr/bin:/bin")));
        let path = completed(Some("/one:/two:/bin".into()), None);
        let folders: Vec<_> = std::env::split_paths(&path).collect();
        assert_eq!(folders[..3], ["/one", "/two", "/bin"].map(PathBuf::from));
        for bare in BARE {
            assert_eq!(folders.iter().filter(|folder| *folder == Path::new(bare)).count(), 1);
        }
        assert!(!is_bare(&path));
    }

    #[test]
    fn the_answer_is_found_among_what_the_shell_says_of_itself() {
        let said = format!("Welcome!\n{MARK}\n/one:/a b/two\n{MARK}\n");
        assert_eq!(answer_in(&said).as_deref(), Some("/one:/a b/two"));
        // Not all of it is there yet, or it has none.
        assert_eq!(answer_in(&format!("{MARK}\n/one:/tw")), None);
        assert_eq!(answer_in(&format!("{MARK}\n{MARK}\n")), None);
        assert_eq!(answer_in("Welcome!"), None);
    }

    /// The real shell of this machine, where it has one.
    #[cfg(unix)]
    #[test]
    fn a_shell_says_its_path_and_a_missing_one_nothing() {
        let path = ask(OsStr::new("/bin/bash"), Duration::from_secs(20)).expect("bash says it");
        assert!(path.contains("/bin"), "{path}");
        assert_eq!(ask(OsStr::new("/bin/no-such-shell"), PATIENCE), None);
    }
}
