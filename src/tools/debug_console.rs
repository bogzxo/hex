//! The Debug Console: the REPL under the Debug sidebar, where a line is evaluated in the frame the
//! debugger is stopped in (`HexDebugging.Immediate.cs`), and for a HIDL session the interactive
//! HIDL console that also takes the time-travel and fix-and-resume commands.
//!
//! This module is the model only: entries, history and the line grammar. Nothing here talks to a
//! debugger. [`super::debug::DebugManager::submit_console`] decides what a [`ConsoleCommand`] does
//! and writes what came back into the log, and a log of Horizon UI shows it.
//!
//! HIDL evaluates read-only expressions (names, fields, indices, arithmetic, comparisons) and
//! rejects calls and assignments, so a line the adapter refuses is shown as the adapter said it,
//! never retried as anything else.

use std::collections::VecDeque;

use super::output::sanitize_output_line;

/// The most entries the log keeps; past it the oldest go.
pub const MAX_CONSOLE_ENTRIES: usize = 2_000;
/// The most lines of history kept for the up and down keys.
pub const MAX_CONSOLE_HISTORY: usize = 200;

/// What an entry of the console is, for its colour and its prefix.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConsoleEntryKind {
    /// A line the user typed.
    Input,
    /// What an expression came to.
    Result,
    /// What the debugger refused or could not do.
    Error,
    /// What the console itself says (help, a command's outcome).
    Info,
    /// What the program or the adapter wrote (stdout, stderr, console).
    Output,
}

/// One line of the console log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConsoleEntry {
    pub kind: ConsoleEntryKind,
    pub text: String,
}

/// What a typed line asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConsoleCommand {
    /// Evaluate it in the selected frame.
    Evaluate(String),
    /// `:clear` empties the log.
    Clear,
    /// `:help` lists the commands.
    Help,
    /// `:back` / `:step-back`: to the previous line.
    StepBack,
    /// `:rewind` / `:reverse`: back to the previous breakpoint or the start of the entry.
    ReverseContinue,
    /// `:timeline` asks where the session is in time.
    Timeline,
    /// `:jump N` / `:tick N`: to the entry of tick N.
    JumpToTick(u64),
    /// `:patch EXPR`: the trapped call's result is what the read-only expression comes to.
    Patch(String),
    /// `:abandon`: ends the entry that trapped.
    Abandon,
    /// `:fix [PATH]`: swaps the saved file in and runs again from the start of the tick or entry.
    Fix(Option<String>),
    /// `:watch EXPR` adds a watch expression.
    Watch(String),
    /// `:values` asks the HIDL server for live values.
    Values,
    /// A `:` line that is not one of these, with the word.
    Unknown(String),
}

/// Reads a typed line. A line is an expression unless it starts with a colon, so `a ? b : c` and a
/// label can never be taken for a command.
pub fn parse_console_line(line: &str) -> Option<ConsoleCommand> {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return None;
    }
    let Some(rest) = trimmed.strip_prefix(':') else {
        return Some(ConsoleCommand::Evaluate(trimmed.to_owned()));
    };
    let rest = rest.trim();
    let (word, argument) = match rest.split_once(char::is_whitespace) {
        Some((word, argument)) => (word, argument.trim()),
        None => (rest, ""),
    };
    Some(match word.to_ascii_lowercase().as_str() {
        "clear" | "cls" => ConsoleCommand::Clear,
        "help" | "?" | "h" => ConsoleCommand::Help,
        "back" | "step-back" | "stepback" | "b" => ConsoleCommand::StepBack,
        "rewind" | "reverse" | "reverse-continue" | "rc" => ConsoleCommand::ReverseContinue,
        "timeline" | "tl" => ConsoleCommand::Timeline,
        "jump" | "tick" | "goto" => match argument.trim_start_matches('#').parse::<u64>() {
            Ok(tick) => ConsoleCommand::JumpToTick(tick),
            Err(_) => ConsoleCommand::Unknown(format!("{word} requires a tick number")),
        },
        "patch" if !argument.is_empty() => ConsoleCommand::Patch(argument.to_owned()),
        "patch" => ConsoleCommand::Unknown("patch requires an expression".to_owned()),
        "abandon" => ConsoleCommand::Abandon,
        "fix" | "fix-and-resume" | "resume" => {
            ConsoleCommand::Fix((!argument.is_empty()).then(|| argument.to_owned()))
        }
        "watch" | "w" if !argument.is_empty() => ConsoleCommand::Watch(argument.to_owned()),
        "watch" | "w" => ConsoleCommand::Unknown("watch requires an expression".to_owned()),
        "values" | "live" => ConsoleCommand::Values,
        other => ConsoleCommand::Unknown(other.to_owned()),
    })
}

/// The lines `:help` prints.
pub fn console_help() -> Vec<&'static str> {
    vec![
        "Expressions are evaluated in the selected stack frame while the program is paused.",
        ":back              step back to the previous line",
        ":rewind            run back to the previous breakpoint or the start of the call",
        ":timeline          show the position in time, the recorded ticks and the markers",
        ":jump N            go to the start of tick N, or of the nearest recorded tick",
        ":patch EXPR        use EXPR as the result of the failed expression and continue",
        ":abandon           skip the failed call and continue",
        ":fix [FILE]        apply the saved FILE (default: the open file) and run the call again",
        ":watch EXPR        add a watch expression",
        ":values            request live values from the HIDL language server",
        ":clear             clear this console",
    ]
}

/// The log, and what was typed.
#[derive(Debug, Clone, Default)]
pub struct DebugConsole {
    entries: VecDeque<ConsoleEntry>,
    /// How many lines there were, those that are gone among them.
    pushed: u64,
    history: Vec<String>,
    revision: u64,
}

impl DebugConsole {
    pub fn new() -> Self {
        Self::default()
    }

    /// Bumped by every change, for a view to know it must repaint.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn entries(&self) -> impl ExactSizeIterator<Item = &ConsoleEntry> {
        self.entries.iter()
    }

    /// The number of the oldest line that is kept, counted from the first one ever.
    pub fn first(&self) -> u64 {
        self.pushed - self.entries.len() as u64
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn history(&self) -> &[String] {
        &self.history
    }

    fn push(&mut self, kind: ConsoleEntryKind, text: impl Into<String>) {
        let text = text.into();
        // A multi-line answer is one entry per line, so each paints and wraps on its own
        for line in text.replace("\r\n", "\n").replace('\r', "\n").split('\n') {
            if self.entries.len() >= MAX_CONSOLE_ENTRIES {
                self.entries.pop_front();
            }
            self.entries.push_back(ConsoleEntry {
                kind,
                text: sanitize_output_line(line),
            });
            self.pushed += 1;
        }
        self.revision += 1;
    }

    pub fn push_input(&mut self, text: impl Into<String>) {
        self.push(ConsoleEntryKind::Input, text);
    }

    pub fn push_result(&mut self, text: impl Into<String>) {
        self.push(ConsoleEntryKind::Result, text);
    }

    pub fn push_error(&mut self, text: impl Into<String>) {
        self.push(ConsoleEntryKind::Error, text);
    }

    pub fn push_info(&mut self, text: impl Into<String>) {
        self.push(ConsoleEntryKind::Info, text);
    }

    pub fn push_output(&mut self, text: impl Into<String>) {
        let text = text.into();
        let text = text.trim_end_matches(['\r', '\n']);
        if !text.is_empty() {
            self.push(ConsoleEntryKind::Output, text);
        }
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.revision += 1;
    }

    /// Keeps a submitted line for the arrow keys, not twice in a row.
    pub fn record_history(&mut self, line: &str) {
        let line = line.trim();
        if line.is_empty() || self.history.last().is_some_and(|last| last == line) {
            return;
        }
        if self.history.len() >= MAX_CONSOLE_HISTORY {
            self.history.remove(0);
        }
        self.history.push(line.to_owned());
    }

    /// The log as text, for Copy.
    pub fn text(&self) -> String {
        let mut out = String::new();
        for (i, entry) in self.entries.iter().enumerate() {
            if i > 0 {
                out.push('\n');
            }
            match entry.kind {
                ConsoleEntryKind::Input => {
                    out.push_str("> ");
                }
                ConsoleEntryKind::Error => out.push_str("! "),
                _ => {}
            }
            out.push_str(&entry.text);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_is_an_expression_unless_it_starts_with_a_colon() {
        assert_eq!(
            parse_console_line("a ? b : c"),
            Some(ConsoleCommand::Evaluate("a ? b : c".into()))
        );
        assert_eq!(parse_console_line(":back"), Some(ConsoleCommand::StepBack));
        assert_eq!(parse_console_line(":jump 12"), Some(ConsoleCommand::JumpToTick(12)));
        assert_eq!(
            parse_console_line(":patch n + 1"),
            Some(ConsoleCommand::Patch("n + 1".into()))
        );
        assert_eq!(parse_console_line("   "), None);
    }
}
