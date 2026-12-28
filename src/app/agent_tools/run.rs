//! Programs that a tool runs and waits for, such as a compiler.

use std::io::{BufRead as _, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use horizon_agent::Cancel;

use crate::tools::catalog::locate_on_path;
use crate::tools::programs;

/// The most lines that are kept of what a program says. The last ones matter.
const MOST_LINES: usize = 20_000;

/// One program with what it is given.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Step {
    pub(super) program: String,
    pub(super) args: Vec<String>,
    pub(super) folder: PathBuf,
}

/// How it ended and what it said.
#[derive(Debug, Default)]
pub(super) struct Ran {
    pub(super) exit: i32,
    pub(super) lines: Vec<String>,
    pub(super) took: Duration,
}

impl Step {
    pub(super) fn new(folder: &Path, program: impl Into<String>, args: &[&str]) -> Self {
        Self { program: program.into(), args: args.iter().map(|&word| word.to_owned()).collect(), folder: folder.to_path_buf() }
    }

    pub(super) fn with(mut self, more: &[&str]) -> Self {
        self.args.extend(more.iter().map(|&word| word.to_owned()));
        self
    }

    /// As somebody would type it, with the program's name alone.
    pub(super) fn shown(&self) -> String {
        let name = Path::new(&self.program).file_stem().map_or_else(|| self.program.clone(), |name| name.to_string_lossy().into_owned());
        let word = |word: &String| if word.contains([' ', '|']) { format!("\"{word}\"") } else { word.clone() };
        std::iter::once(name).chain(self.args.iter().map(word)).collect::<Vec<_>>().join(" ")
    }

    /// Runs it to its end. With `cancel`, or after `limit`, it ends with everything it has started.
    pub(super) fn run(&self, limit: Duration, cancel: &Cancel) -> Result<Ran, String> {
        let program = locate_on_path(&self.program).ok_or_else(|| format!("{} isn't installed here, or isn't on the PATH.", self.program))?;
        let mut command = horizon_tooling::process::hidden(program);
        command.args(&self.args).current_dir(&self.folder).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
        for (name, value) in [
            ("NO_COLOR", "1"),
            ("CARGO_TERM_COLOR", "never"),
            ("CARGO_TERM_PROGRESS_WHEN", "never"),
            ("DOTNET_NOLOGO", "1"),
            ("DOTNET_CLI_UI_LANGUAGE", "en"),
            ("PYTHONUNBUFFERED", "1"),
            ("PYTHONIOENCODING", "utf-8"),
        ] {
            command.env(name, value);
        }
        let begun = Instant::now();
        let mut started = programs::start(command).map_err(|why| format!("{} didn't start: {why}", self.shown()))?;
        let (send, said) = mpsc::channel();
        read_lines(started.child.stdout.take(), send.clone());
        read_lines(started.child.stderr.take(), send);
        let mut lines = std::collections::VecDeque::new();
        let mut last_words = programs::LastWords::default();
        loop {
            match said.recv_timeout(Duration::from_millis(100)) {
                Ok(line) => {
                    if lines.len() == MOST_LINES {
                        lines.pop_front();
                    }
                    lines.push_back(line);
                    last_words.heard();
                }
                Err(RecvTimeoutError::Disconnected) => break,
                Err(RecvTimeoutError::Timeout) if matches!(started.child.try_wait(), Ok(Some(_))) && last_words.are_over() => break,
                Err(RecvTimeoutError::Timeout) => {}
            }
            if cancel.is_stopped() {
                return Err(format!("{} was stopped.", self.shown()));
            }
            if begun.elapsed() > limit {
                return Err(format!("{} wasn't done after {} minutes and was ended.", self.shown(), limit.as_secs() / 60));
            }
        }
        let status = started.child.wait().map_err(|why| why.to_string())?;
        started.let_go();
        Ok(Ran { exit: status.code().unwrap_or(-1), lines: lines.into(), took: begun.elapsed() })
    }
}

fn read_lines(pipe: Option<impl Read + Send + 'static>, send: Sender<String>) {
    let Some(pipe) = pipe else { return };
    std::thread::spawn(move || {
        for line in BufReader::new(pipe).split(b'\n').map_while(Result::ok) {
            if send.send(String::from_utf8_lossy(&line).trim_end_matches('\r').to_owned()).is_err() {
                break;
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shell(line: &str) -> Step {
        let folder = std::env::temp_dir();
        if cfg!(windows) { Step::new(&folder, "cmd", &["/d", "/c", line]) } else { Step::new(&folder, "sh", &["-c", line]) }
    }

    #[test]
    fn a_program_tells_how_it_ended_and_what_it_said() {
        let ran = shell("echo one&& echo two 1>&2&& exit 3").run(Duration::from_secs(30), &Cancel::default()).expect("it runs");
        let mut lines: Vec<&str> = ran.lines.iter().map(|line| line.trim()).collect();
        lines.sort_unstable();
        assert_eq!((ran.exit, lines), (3, vec!["one", "two"]));
    }

    #[test]
    fn one_that_is_stopped_or_missing_says_so() {
        let cancel = Cancel::default();
        cancel.stop();
        let long = if cfg!(windows) { "ping -n 30 127.0.0.1" } else { "sleep 30" };
        let begun = Instant::now();
        assert!(shell(long).run(Duration::from_secs(60), &cancel).expect_err("stopped").ends_with("was stopped."));
        assert!(shell(long).run(Duration::ZERO, &Cancel::default()).expect_err("too long").contains("wasn't done"));
        assert!(begun.elapsed() < Duration::from_secs(20));
        let missing = Step::new(&std::env::temp_dir(), "no-such-program-here", &["--fast"]);
        assert!(missing.run(Duration::from_secs(5), &Cancel::default()).expect_err("missing").contains("isn't installed"));
        assert_eq!(missing.with(&["two words"]).shown(), "no-such-program-here --fast \"two words\"");
    }
}
