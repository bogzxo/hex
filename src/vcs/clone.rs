//! Makes a copy of a repository from somewhere else in a new folder, which can take many minutes. So it runs on a
//! thread of its own beside what the open repositories do, says how far it is, and can be ended.

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant};

use super::process;
use super::repository::explain_network;
use super::trust::is_of_another_git;
use crate::tools::programs;

/// What git may use to reach another repository. It knows others that start any program an address names.
const PROTOCOLS: &str = "file:git:http:https:ssh";
/// How much of what git says is kept for the case that it fails.
const LONGEST_SAID: usize = 8 * 1024;

const CANCELLED: &str = "It was cancelled.";
/// How long Hex waits when it closes until the half of a copy is gone.
const LAST_MOMENT: Duration = Duration::from_secs(3);

type Wake = Arc<dyn Fn() + Send + Sync>;

enum News {
    /// `Receiving objects 45%`
    At(String),
    Done(Result<(), String>),
}

/// A copy that is being made.
pub struct Cloning {
    pub from: String,
    pub into: PathBuf,
    /// How far it is, in the words of git.
    pub at: String,
    news: Receiver<News>,
    stop: Arc<AtomicBool>,
}

impl Cloning {
    /// Starts to copy the repository at `from` into a new folder in `beside`. The folder is made at once, so that it is
    /// certain that nothing was in it.
    pub fn start(from: &str, beside: &Path, wake: Wake) -> Result<Self, String> {
        if !process::is_enabled() {
            return Err(process::DISABLED_REASON.to_owned());
        }
        let from = address(from)?;
        let into = new_folder(beside, &name_of(&from))?;
        let (tell, news) = channel();
        let stop = Arc::new(AtomicBool::new(false));
        let cloning = Self { from: from.clone(), into: into.clone(), at: String::new(), news, stop: Arc::clone(&stop) };
        std::thread::spawn(move || {
            let mut said = run(&from, &into, &stop, &tell, &wake);
            if stop.load(Ordering::Acquire) {
                remove(&into);
                said = Err(CANCELLED.to_owned());
            } else if said.is_err() {
                // Git has taken away what it wrote. Whatever else is there by now isn't ours.
                let _ = fs::remove_dir(&into);
            }
            let _ = tell.send(News::Done(said));
            wake();
        });
        Ok(cloning)
    }

    pub fn name(&self) -> String {
        self.into.file_name().unwrap_or_default().to_string_lossy().into_owned()
    }

    /// Ends it, and what is there of the copy goes.
    pub fn stop(&self) {
        self.stop.store(true, Ordering::Release);
    }

    pub fn is_stopped(&self) -> bool {
        self.stop.load(Ordering::Acquire)
    }

    /// Takes in what git said since the last call. How it ended, once it has.
    pub fn poll(&mut self) -> Option<Result<(), String>> {
        for news in self.news.try_iter() {
            match news {
                News::At(at) => self.at = at,
                News::Done(done) => return Some(done),
            }
        }
        None
    }
}

/// A Hex that closes doesn't leave half a copy behind.
impl Drop for Cloning {
    fn drop(&mut self) {
        self.stop();
        let end = Instant::now() + LAST_MOMENT;
        while let Ok(News::At(_)) = self.news.recv_timeout(end.saturating_duration_since(Instant::now())) {}
    }
}

/// Windows lets go of the files of a program that was ended a moment later.
fn remove(folder: &Path) {
    for _ in 0..50 {
        match fs::remove_dir_all(folder) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => std::thread::sleep(Duration::from_millis(20)),
            _ => return,
        }
    }
}

fn run(from: &str, into: &Path, stop: &AtomicBool, tell: &Sender<News>, wake: &Wake) -> Result<(), String> {
    let mut git = horizon_tooling::process::hidden("git");
    is_of_another_git(&mut git);
    git.args(["-c", "help.autocorrect=0", "-c", "core.fsmonitor=false", "-c", "submodule.recurse=false"])
        .args(["clone", "--progress", "--", from])
        .arg(into)
        .env("GIT_ALLOW_PROTOCOL", PROTOCOLS)
        // There is no terminal to ask in. A credential manager with a window of its own may ask, since somebody
        // wants this copy and sits in front of it.
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("LC_ALL", "C");
    // A folder that is in a repository has nothing to say about another one.
    if let Some(home) = std::env::home_dir().filter(|home| home.is_dir()) {
        git.current_dir(home);
    }
    follow(git, stop, &mut |at| {
        let _ = tell.send(News::At(at));
        wake();
    })
}

/// Runs git to its end and passes on how far it is.
fn follow(mut git: Command, stop: &AtomicBool, tell: &mut dyn FnMut(String)) -> Result<(), String> {
    git.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped());
    let mut git = programs::start(git).map_err(|error| error.to_string())?;
    let mut pipe = git.child.stderr.take().expect("it was asked for");
    let (pass, parts) = channel();
    std::thread::spawn(move || {
        let mut part = [0; 4096];
        while let Ok(size @ 1..) = pipe.read(&mut part) {
            if pass.send(part[..size].to_vec()).is_err() {
                return;
            }
        }
    });
    let mut said = Said::default();
    loop {
        if stop.load(Ordering::Acquire) {
            return Err(CANCELLED.to_owned());
        }
        match parts.recv_timeout(Duration::from_millis(100)) {
            Ok(part) => {
                if let Some(at) = said.take(&part) {
                    tell(at);
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
    let ended = git.child.wait().map_err(|error| error.to_string())?;
    if ended.success() { Ok(()) } else { Err(explain_network(said.text())) }
}

/// What git writes on its way. How far it is comes again and again on one line, with a carriage return at its end.
#[derive(Default)]
struct Said {
    line: Vec<u8>,
    rest: String,
    at: String,
}

impl Said {
    /// How far git is, if that is new.
    fn take(&mut self, part: &[u8]) -> Option<String> {
        let before = self.at.clone();
        for byte in part {
            if !matches!(byte, b'\r' | b'\n') {
                self.line.push(*byte);
                continue;
            }
            let line = String::from_utf8_lossy(&std::mem::take(&mut self.line)).trim().to_owned();
            if let Some(at) = progress(&line) {
                self.at = at;
            } else if !line.is_empty() && !line.starts_with("Cloning into ") && self.rest.len() + line.len() < LONGEST_SAID {
                self.rest.push_str(&line);
                self.rest.push('\n');
            }
        }
        (self.at != before).then(|| self.at.clone())
    }

    fn text(mut self) -> String {
        self.take(b"\n");
        if self.rest.is_empty() { "Git ended without saying why.".to_owned() } else { self.rest.trim_end().to_owned() }
    }
}

/// `Receiving objects 45%` of `Receiving objects:  45% (450/1000), 1.20 MiB | 1.10 MiB/s`.
fn progress(line: &str) -> Option<String> {
    let line = line.strip_prefix("remote: ").unwrap_or(line);
    let (what, rest) = line.split_once(':')?;
    let (percent, _) = rest.trim_start().split_once('%')?;
    percent.parse::<u8>().ok().map(|percent| format!("{what} {percent}%"))
}

/// The address as git gets it. `owner/name` is one on GitHub, as in GitHub's own programs.
pub fn address(typed: &str) -> Result<String, String> {
    let typed = typed.trim();
    // People copy the whole line of a page.
    let typed = typed.strip_prefix("git clone ").unwrap_or(typed).trim().trim_matches('"');
    if typed.is_empty() || typed.starts_with('-') || typed.contains(char::is_control) {
        return Err("That isn't the address of a repository.".to_owned());
    }
    let is_name = |part: &str| {
        part.starts_with(char::is_alphanumeric) && part.chars().all(|letter| letter.is_ascii_alphanumeric() || "-_.".contains(letter))
    };
    Ok(match typed.split_once('/') {
        Some((owner, name)) if is_name(owner) && is_name(name) => format!("https://github.com/{typed}"),
        _ => typed.to_owned(),
    })
}

/// The name of the folder for a repository, the last part of its address without `.git`.
fn name_of(from: &str) -> String {
    let from = from.trim_end_matches(['/', '\\']);
    let from = from.strip_suffix(".git").unwrap_or(from).trim_end_matches(['/', '\\']);
    let last = from.rsplit(['/', '\\', ':']).next().unwrap_or_default();
    let name: String = last.chars().filter(|letter| !letter.is_control() && !r#"<>:"|?*"#.contains(*letter)).collect();
    let name = name.trim_matches(['.', ' ']);
    if name.is_empty() { "repository".to_owned() } else { name.to_owned() }
}

/// Makes a folder that wasn't there, `name` or `name-2` and so on.
fn new_folder(beside: &Path, name: &str) -> Result<PathBuf, String> {
    for n in 1..1000 {
        let into = beside.join(if n == 1 { name.to_owned() } else { format!("{name}-{n}") });
        match fs::create_dir(&into) {
            Ok(()) => return Ok(into),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(format!("{}: {error}", into.display())),
        }
    }
    Err(format!("{} has too many folders of this name.", beside.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_folder_is_called_like_the_repository() {
        for (from, name) in [
            ("https://example.com/people/tools.git", "tools"),
            ("https://example.com/people/tools/", "tools"),
            ("git@example.com:people/tools.git", "tools"),
            ("git@example.com:tools.git/", "tools"),
            (r"C:\work\tools", "tools"),
            ("/srv/git/tools/.git", "tools"),
            ("https://example.com/..", "repository"),
            ("https://example.com/a?b", "ab"),
            ("https://example.com/größe.git", "größe"),
        ] {
            assert_eq!(name_of(from), name, "{from}");
        }
        assert_eq!(address(" git clone https://example.com/a.git \n").as_deref(), Ok("https://example.com/a.git"));
        assert_eq!(address("people/tools.git").as_deref(), Ok("https://github.com/people/tools.git"));
        for kept in ["./tools", "../tools", "/srv/tools", "C:/work/tools", "people/more/tools", "git@example.com:people/tools"] {
            assert_eq!(address(kept).as_deref(), Ok(kept));
        }
        for wrong in ["", "  ", "--upload-pack=x", "git clone --mirror a", "a\nb"] {
            assert!(address(wrong).is_err(), "{wrong:?}");
        }
    }

    #[test]
    fn what_git_says_is_told_apart_from_how_far_it_is() {
        let mut said = Said::default();
        assert_eq!(said.take(b"Cloning into 'x'...\nremote: Counting obj"), None);
        assert_eq!(said.take(b"ects:  10% (1/10)\rremote: Counting objects:  20% (2/10)\r").as_deref(), Some("Counting objects 20%"));
        assert_eq!(said.take(b"Receiving objects:  45% (450/1000), 1.20 MiB | 1.10 MiB/s\r").as_deref(), Some("Receiving objects 45%"));
        assert_eq!(said.take(b"Receiving objects:  45% (451/1000), 1.21 MiB | 1.10 MiB/s\r"), None, "nothing new");
        said.take("fatal: early EOF \u{fc}\nfatal: index-pack failed".as_bytes());
        assert_eq!(said.text(), "fatal: early EOF \u{fc}\nfatal: index-pack failed");
        assert_eq!(Said::default().text(), "Git ended without saying why.");
    }

    fn scratch(name: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("hex-clone-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).expect("a folder");
        folder
    }

    fn finish(cloning: &mut Cloning) -> Result<(), String> {
        let end = Instant::now() + Duration::from_secs(60);
        loop {
            if let Some(done) = cloning.poll() {
                return done;
            }
            assert!(Instant::now() < end, "it takes too long, {}", cloning.at);
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn a_refused_copy_leaves_no_folder_and_nothing_that_was_there_is_touched() {
        let folder = scratch("refused");
        fs::create_dir(folder.join("tools")).expect("a folder");
        fs::write(folder.join("tools/mine.txt"), "mine").expect("a file");
        let missing = folder.join("nowhere").join("tools");
        let mut cloning = Cloning::start(&missing.display().to_string(), &folder, Arc::new(|| {})).expect("started");
        assert_eq!(cloning.into, folder.join("tools-2"));
        let why = finish(&mut cloning).expect_err("nothing is there");
        assert!(why.contains("nowhere"), "{why}");
        assert!(!folder.join("tools-2").exists());
        assert_eq!(fs::read_to_string(folder.join("tools/mine.txt")).expect("the file"), "mine");
        // An address that would start a program is none.
        let mut cloning = Cloning::start("ext::git --version", &folder, Arc::new(|| {})).expect("started");
        let why = finish(&mut cloning).expect_err("not allowed");
        assert!(why.contains("not allowed"), "{why}");
        let _ = fs::remove_dir_all(&folder);
    }

    #[test]
    fn a_stopped_copy_ends_at_once_and_its_folder_goes() {
        let folder = scratch("stopped");
        // Whoever answers here never says a word, like a server that hangs.
        let silent = std::net::TcpListener::bind(("127.0.0.1", 0)).expect("a port");
        let from = format!("git://127.0.0.1:{}/tools.git", silent.local_addr().expect("the port").port());
        let mut cloning = Cloning::start(&from, &folder, Arc::new(|| {})).expect("started");
        let into = cloning.into.clone();
        let _asks = silent.accept().expect("git asks");
        assert!(into.exists());
        cloning.stop();
        assert!(finish(&mut cloning).is_err());
        assert!(!into.exists());
        // Hex closes while git still waits.
        let cloning = Cloning::start(&from, &folder, Arc::new(|| {})).expect("started");
        let into = cloning.into.clone();
        let _asks = silent.accept().expect("git asks");
        drop(cloning);
        assert!(!into.exists());
        let _ = fs::remove_dir_all(&folder);
    }
}
