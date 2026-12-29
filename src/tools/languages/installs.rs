//! The installations that somebody asked for in Languages and Tools. One is at work and the others wait, since two package managers
//! at once get in each other's way. One that failed stays until it is tried again.

use std::sync::mpsc::TryRecvError;

use crate::tools::debuggers::download_for;
use crate::tools::setup_flow::{Does, Event, Runner, Step, Wake, run};

/// So much of what the programs said is kept.
const MOST_SAID: usize = 400;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum How {
    Waits,
    AtWork,
    /// With the number that the program ended with, if it was started.
    Failed(Option<i32>),
}

/// What is installed for one part of a language.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Install {
    pub part: String,
    pub steps: Vec<Step>,
    /// The step that is at work, or that failed.
    pub at: usize,
    pub how: How,
    pub said: Vec<String>,
    /// How many bytes of a download are there.
    pub got: Option<u64>,
}

impl Install {
    fn new(part: String, steps: Vec<Step>) -> Self {
        Self { part, steps, at: 0, how: How::Waits, said: Vec::new(), got: None }
    }

    /// `Installing Node.js, 1 of 2`.
    #[must_use]
    pub fn at_work(&self) -> String {
        let step = self.steps.get(self.at).map_or("", |step| &step.at_work);
        if self.steps.len() > 1 { format!("{step} ({} of {})", self.at + 1, self.steps.len()) } else { step.to_owned() }
    }

    /// How far a download is, `31 of about 50 MB` and the share. Nobody knows it of a program that installs something.
    #[must_use]
    pub fn progress(&self) -> Option<(String, f32)> {
        const MB: f32 = 1_000_000.0;
        let Does::Fetch(adapter) = &self.steps.get(self.at)?.does else { return None };
        let size = download_for(adapter)?.size;
        let all: f32 = size.split(' ').next()?.parse().ok()?;
        let got = self.got? as f32 / MB;
        Some((format!("{got:.0} of ≈ {size}"), (got / all).min(1.0)))
    }

    /// Why it failed, in words for somebody who doesn't read what the program said.
    #[must_use]
    pub fn why(&self) -> String {
        let said = self.said.join("\n").to_lowercase();
        let has = |words: &[&str]| words.iter().any(|word| said.contains(word));
        let how = match &self.how {
            How::Failed(Some(code)) => format!("The installer failed with exit code {code}."),
            _ => "Can't start the installer.".to_owned(),
        };
        if has(&["is not recognized as", "command not found", "not found: ", ": not found"]) {
            "Installer not found. If you have installed it recently, click Check Again.".to_owned()
        } else if has(&["access is denied", "permission denied", "eacces", "eperm", "requires elevation", "administrator privileges"]) {
            "Access denied. The installer may need administrator rights.".to_owned()
        } else if has(&["enotfound", "etimedout", "econnre", "could not resolve", "getaddrinfo", "connection timed out", "failed to establish", "network is unreachable", "0x80072ee7", "no such host"]) {
            "Can't connect to the download server.".to_owned()
        } else if has(&["no space left", "enospc", "not enough space on the disk"]) {
            "Disk full.".to_owned()
        } else {
            how
        }
    }

    fn says(&mut self, line: String) {
        if self.said.len() >= MOST_SAID {
            self.said.remove(0);
        }
        self.said.push(line);
    }
}

/// All of them.
#[derive(Default)]
pub struct Installs {
    all: Vec<Install>,
    /// Of the first one that is at work.
    runner: Option<Runner>,
    wake: Wake,
}

impl std::fmt::Debug for Installs {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Installs").field("all", &self.all).finish_non_exhaustive()
    }
}

impl Installs {
    #[must_use]
    pub fn all(&self) -> &[Install] {
        &self.all
    }

    /// Installs `part`, after those that wait already.
    pub fn begin(&mut self, part: String, steps: Vec<Step>, wake: Wake) {
        let is_there = self.all.iter().any(|install| install.part == part && !matches!(install.how, How::Failed(_)));
        if steps.is_empty() || is_there {
            return;
        }
        self.all.retain(|install| install.part != part);
        self.all.push(Install::new(part, steps));
        self.wake = wake;
        self.go_on();
    }

    /// Ends it, or takes it away before it begins.
    pub fn stop(&mut self, part: &str) {
        let Some(at) = self.all.iter().position(|install| install.part == part) else { return };
        if self.all.remove(at).how == How::AtWork {
            self.runner = None;
        }
        self.go_on();
    }

    fn go_on(&mut self) {
        if self.runner.is_none()
            && let Some(next) = self.all.iter_mut().find(|install| install.how == How::Waits)
        {
            next.how = How::AtWork;
            self.runner = Some(run(next.steps.clone(), self.wake.clone()));
        }
    }

    /// The next thing that is new.
    pub fn hear(&mut self) -> Option<Heard> {
        // A thread that is gone without a word has failed.
        let event = match self.runner.as_ref()?.events.try_recv() {
            Ok(event) => event,
            Err(TryRecvError::Empty) => return None,
            Err(TryRecvError::Disconnected) => Event::Ended(Err(None)),
        };
        let at = self.all.iter().position(|install| install.how == How::AtWork)?;
        let install = &mut self.all[at];
        match event {
            Event::Began(step) => (install.at, install.got) = (step, None),
            Event::Said(line) => install.says(line),
            Event::Got(bytes) => install.got = Some(bytes),
            Event::Ended(how) => {
                let part = install.part.clone();
                let name = install.steps.last().map(|step| step.name.clone()).unwrap_or_default();
                self.runner = None;
                match how {
                    Ok(()) => {
                        self.all.remove(at);
                    }
                    Err(code) => install.how = How::Failed(code),
                }
                self.go_on();
                return Some(Heard::Ended { part, name, is_there: how.is_ok() });
            }
        }
        Some(Heard::More)
    }
}

/// What came of an installation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Heard {
    More,
    /// `name` is empty for something of the folder.
    Ended { part: String, name: String, is_there: bool },
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;

    fn step(command: &str) -> Step {
        Step::install("it", Does::Run { command: command.to_owned(), folder: None })
    }

    fn end_of(installs: &mut Installs) -> (String, bool) {
        let until = Instant::now() + Duration::from_secs(30);
        loop {
            if let Some(Heard::Ended { part, is_there, .. }) = installs.hear() {
                return (part, is_there);
            }
            assert!(Instant::now() < until, "it doesn't end: {installs:?}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn one_goes_after_the_other_and_one_that_failed_stays() {
        let mut installs = Installs::default();
        installs.begin("a".to_owned(), vec![step("echo a line&& exit 3")], None);
        installs.begin("b".to_owned(), vec![step("echo b")], None);
        installs.begin("b".to_owned(), vec![step("echo twice")], None);
        let how = |installs: &Installs| installs.all().iter().map(|install| (install.part.clone(), install.how.clone())).collect::<Vec<_>>();
        assert_eq!(how(&installs), [("a".to_owned(), How::AtWork), ("b".to_owned(), How::Waits)]);
        assert_eq!(end_of(&mut installs), ("a".to_owned(), false));
        let failed = &installs.all()[0];
        assert_eq!((failed.said.clone(), failed.why()), (vec!["a line".to_owned()], "The installer failed with exit code 3.".to_owned()));
        assert_eq!(end_of(&mut installs), ("b".to_owned(), true));
        assert_eq!(how(&installs), [("a".to_owned(), How::Failed(Some(3)))]);
        installs.begin("a".to_owned(), vec![step("echo again")], None);
        assert_eq!(end_of(&mut installs), ("a".to_owned(), true));
        assert!(installs.all().is_empty());
    }

    #[test]
    fn stopping_one_lets_the_next_begin() {
        let mut installs = Installs::default();
        let long = if cfg!(windows) { "ping -n 60 127.0.0.1 >nul" } else { "sleep 60" };
        installs.begin("a".to_owned(), vec![step(long)], None);
        installs.begin("b".to_owned(), vec![step(long)], None);
        installs.begin("c".to_owned(), vec![step("echo c")], None);
        installs.stop("b");
        installs.stop("a");
        assert_eq!(end_of(&mut installs), ("c".to_owned(), true));
    }

    #[test]
    fn a_failure_says_in_words_what_somebody_can_do_about() {
        let why = |line: &str| {
            let mut install = Install::new("a".to_owned(), vec![step("a")]);
            (install.how, install.said) = (How::Failed(Some(1)), vec![line.to_owned()]);
            install.why()
        };
        assert!(why("npm error code EACCES").starts_with("Access denied"));
        assert!(why("npm error getaddrinfo ENOTFOUND registry.npmjs.org").starts_with("Can't connect to the download server"));
        assert!(why("'npm' is not recognized as an internal or external command,").starts_with("Installer not found"));
        assert_eq!(why("Something else"), "The installer failed with exit code 1.");
    }
}
