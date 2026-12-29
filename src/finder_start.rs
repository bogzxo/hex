//! A start from the Finder or the Dock of a Mac. The system gives a program there four folders of its own to look for
//! others in and `/` to work in. What a person has installed is only known to their shell, so git with its hooks,
//! rust-analyzer with its cargo and every tool of theirs would be missing.
//!
//! The shell is asked for its `PATH`, and the program goes on with that in the home folder. An interactive shell can
//! take a second to say it, so the answer is kept for the next start and asked for again in the background.
//!
//! A start from the menu of a Linux desktop is much the same. What stands in `.bashrc`, such as nvm, isn't known there.

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// What the system gives, and what is found without anybody saying so.
const BARE: [&str; 4] = ["/usr/bin", "/bin", "/usr/sbin", "/sbin"];
const USUAL: [&str; 3] = ["/opt/homebrew/bin", "/opt/homebrew/sbin", "/usr/local/bin"];
const USUAL_AT_HOME: [&str; 2] = [".cargo/bin", ".local/bin"];
const KEPT: &str = "shell_path";
/// The first start waits as long as this. Without an answer it makes do with the usual folders.
const PATIENCE: Duration = Duration::from_secs(2);
/// The shell's own files may print something as well.
const MARK: &str = "--hex-path--";

/// Whether these are the system's folders and no others.
#[cfg_attr(target_os = "linux", allow(dead_code))]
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
    // On Linux some distributions only add to what the desktop has given.
    let begins_with = std::env::var_os("PATH").filter(|_| cfg!(target_os = "linux")).unwrap_or_else(|| BARE.join(":").into());
    let mut asked = Command::new(shell);
    // An interactive shell that isn't in the foreground of its terminal stops its whole process group, and Hex mustn't be in there.
    crate::tools::programs::group(&mut asked);
    let mut child = asked
        .args(["-l", "-i", "-c"])
        .arg(format!("echo {MARK}; /usr/bin/printenv PATH; echo {MARK}"))
        .env("PATH", begins_with)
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
    let usual = if cfg!(target_os = "linux") { "/bin/sh" } else { "/bin/zsh" };
    std::env::var_os("SHELL").filter(|shell| !shell.is_empty()).unwrap_or_else(|| usual.into())
}

fn keep(file: &Path, path: &str) {
    if std::fs::read_to_string(file).is_ok_and(|kept| kept == path) {
        return;
    }
    if let Some(folder) = file.parent() {
        let _ = crate::profile::make_folder(folder);
    }
    let _ = std::fs::write(file, path);
}

fn kept_in(file: Option<&Path>) -> Option<String> {
    std::fs::read_to_string(file?).ok().filter(|path| path.starts_with('/'))
}

/// Asks once more in the background, for the next start.
fn ask_again(file: PathBuf) {
    std::thread::spawn(move || {
        if let Some(path) = ask(&shell(), Duration::from_secs(20)) {
            keep(&file, &path);
        }
    });
}

/// Whether a Linux desktop has given these, with nothing in them that somebody has set up.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn is_of_a_desktop(path: &OsStr, home: Option<&Path>) -> bool {
    const OF_THE_SYSTEM: [&str; 5] = ["/usr/local/bin", "/usr/local/sbin", "/usr/games", "/usr/local/games", "/snap/bin"];
    std::env::split_paths(path).all(|folder| {
        BARE.iter().chain(&OF_THE_SYSTEM).any(|own| folder == Path::new(own))
            || home.is_some_and(|home| folder.strip_prefix(home).is_ok_and(|rest| ["bin", ".local/bin"].iter().any(|own| rest == Path::new(own))))
    })
}

/// To be called first of all, before anything else runs beside it. Nothing may change the `PATH` of a program that runs, so it
/// is started again in its own place with the right one.
#[cfg(target_os = "linux")]
pub fn put_right() {
    use std::io::IsTerminal;
    use std::os::unix::process::CommandExt;

    let now = std::env::var_os("PATH").unwrap_or_default();
    let home = std::env::var_os("HOME").map(PathBuf::from).filter(|home| home.is_dir());
    let file = crate::app::data_root_dir().map(|root| root.join(KEPT));
    let kept = kept_in(file.as_deref());
    // This is the second time, or a window that another Hex has opened.
    if let (Some(file), Some(kept)) = (&file, &kept)
        && completed(Some(kept.clone()), home.as_deref()) == now
    {
        return ask_again(file.clone());
    }
    // An interactive shell would take the terminal away from the one that Hex was started in, which has the right PATH anyway.
    // `hex > log &` has none of the three, and the terminal is still there.
    let in_terminal = std::io::stdin().is_terminal()
        || std::io::stdout().is_terminal()
        || std::io::stderr().is_terminal()
        || std::fs::File::open("/dev/tty").is_ok();
    if in_terminal || !is_of_a_desktop(&now, home.as_deref()) {
        return;
    }
    let path = kept.or_else(|| {
        let path = ask(&shell(), PATIENCE)?;
        if let Some(file) = &file {
            keep(file, &path);
        }
        Some(path)
    });
    let path = completed(path.or_else(|| now.to_str().map(str::to_owned)), home.as_deref());
    if path == now {
        return;
    }
    if let Ok(program) = std::env::current_exe() {
        let mut args = std::env::args_os();
        let name = args.next().unwrap_or_else(|| program.clone().into());
        // It only comes back if that went wrong, and then Hex goes on with what it has.
        let _ = Command::new(program).arg0(name).args(args).env("PATH", path).exec();
    }
}

/// To be called first of all, before anything else runs beside it.
#[cfg(not(target_os = "linux"))]
pub fn put_right() {
    if !cfg!(target_os = "macos") || !std::env::var_os("PATH").is_none_or(|path| is_bare(&path)) {
        return;
    }
    let file = crate::app::data_root_dir().map(|root| root.join(KEPT));
    let kept = kept_in(file.as_deref());
    let known = kept.is_some();
    let path = kept.or_else(|| {
        let path = ask(&shell(), PATIENCE)?;
        if let Some(file) = &file {
            keep(file, &path);
        }
        Some(path)
    });
    let home = std::env::var_os("HOME").map(PathBuf::from).filter(|home| home.is_dir());
    let path = completed(path, home.as_deref());
    #[cfg(target_os = "macos")]
    horizon_macos::set_path(&path);
    #[cfg(not(target_os = "macos"))]
    drop(path);
    if let Some(home) = home.filter(|_| std::env::current_dir().is_ok_and(|folder| folder == Path::new("/"))) {
        let _ = std::env::set_current_dir(home);
    }
    if let Some(file) = file.filter(|_| known) {
        ask_again(file);
    }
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
    fn what_a_linux_desktop_gives_is_known_from_what_somebody_has_set_up() {
        if cfg!(windows) {
            return;
        }
        let home = Some(Path::new("/home/ada"));
        let given = "/home/ada/.local/bin:/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin:/usr/games:/snap/bin";
        assert!(is_of_a_desktop(OsStr::new(given), home));
        assert!(!is_of_a_desktop(OsStr::new(given), Some(Path::new("/home/bob"))));
        assert!(!is_of_a_desktop(OsStr::new("/home/ada/.nvm/versions/node/v22/bin:/usr/bin"), home));
        // The second start finds what the first one has made of it.
        let path = completed(Some("/one:/usr/bin".into()), None);
        assert_eq!(completed(Some("/one:/usr/bin".into()), None), path);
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

    /// An interactive shell stops its group when another one has the terminal, and Hex mustn't be in there.
    #[cfg(unix)]
    #[test]
    fn the_shell_that_is_asked_cannot_stop_hex() {
        use std::os::unix::fs::PermissionsExt;
        let folder = tempfile::tempdir().unwrap();
        let shell = folder.path().join("shell");
        std::fs::write(&shell, format!("#!/bin/sh\necho {MARK}; echo /$$/$(ps -o pgid= -p $$ | tr -d ' '); echo {MARK}\n")).unwrap();
        std::fs::set_permissions(&shell, std::fs::Permissions::from_mode(0o755)).unwrap();
        let said = ask(shell.as_os_str(), Duration::from_secs(20)).expect("the script answers");
        let (process, group) = said[1..].split_once('/').expect("two numbers");
        assert_eq!(process, group, "the shell is in the group of Hex");
    }

    /// The real shell of this machine, where it has one.
    #[cfg(unix)]
    #[test]
    fn a_shell_says_its_path_and_a_missing_one_nothing() {
        assert_eq!(ask(OsStr::new("/bin/no-such-shell"), PATIENCE), None);
        // With a terminal the shell waits for its turn there. A start that asks has none.
        if std::fs::File::open("/dev/tty").is_ok() {
            return;
        }
        let path = ask(OsStr::new("/bin/bash"), Duration::from_secs(20)).expect("bash says it");
        assert!(path.contains("/bin"), "{path}");
    }
}
