//! The Debug Console: the REPL under the Debug sidebar, where a line is evaluated in the frame the
//! debugger is stopped in (`HexDebugging.Immediate.cs`), and for a HIDL session the interactive
//! HIDL console that also takes the time-travel and fix-and-resume commands.
//!
//! This module is the model only: entries, history and the line grammar. Nothing here talks to a
//! debugger. [`super::debug::DebugManager::submit_console`] decides what a [`ConsoleCommand`] does
//! and writes what came back into the log, and the widgets in [`super::debug_ui`] paint it.
//!
//! HIDL evaluates read-only expressions (names, fields, indices, arithmetic, comparisons) and
//! rejects calls and assignments, so a line the adapter refuses is shown as the adapter said it,
//! never retried as anything else.

use std::collections::VecDeque;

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
            Err(_) => ConsoleCommand::Unknown(format!("{word} needs a tick number")),
        },
        "patch" if !argument.is_empty() => ConsoleCommand::Patch(argument.to_owned()),
        "patch" => ConsoleCommand::Unknown("patch needs an expression".to_owned()),
        "abandon" => ConsoleCommand::Abandon,
        "fix" | "fix-and-resume" | "resume" => {
            ConsoleCommand::Fix((!argument.is_empty()).then(|| argument.to_owned()))
        }
        "watch" | "w" if !argument.is_empty() => ConsoleCommand::Watch(argument.to_owned()),
        "watch" | "w" => ConsoleCommand::Unknown("watch needs an expression".to_owned()),
        "values" | "live" => ConsoleCommand::Values,
        other => ConsoleCommand::Unknown(other.to_owned()),
    })
}

/// The lines `:help` prints.
pub fn console_help() -> Vec<&'static str> {
    vec![
        "An expression is evaluated in the selected frame while the program is stopped.",
        ":back              step back to the previous line (time travel)",
        ":rewind            reverse-continue to the previous breakpoint or the start of the entry",
        ":timeline          where the session is in time, the retained ticks and the markers",
        ":jump N            stop at the entry of tick N (the nearest retained one)",
        ":patch EXPR        answer the trapped call with what EXPR comes to, and go on",
        ":abandon           end the entry that trapped",
        ":fix [FILE]        swap the saved FILE (the open one when none) in and run again",
        ":watch EXPR        add a watch expression",
        ":values            ask the HIDL server for live values",
        ":clear             empty this log",
    ]
}

/// The log, the history and the position in the history.
#[derive(Debug, Clone, Default)]
pub struct DebugConsole {
    entries: VecDeque<ConsoleEntry>,
    history: Vec<String>,
    cursor: Option<usize>,
    draft: String,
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

    pub fn entries(&self) -> impl Iterator<Item = &ConsoleEntry> {
        self.entries.iter()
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
        for line in text.replace("\r\n", "\n").split('\n') {
            if self.entries.len() >= MAX_CONSOLE_ENTRIES {
                self.entries.pop_front();
            }
            self.entries.push_back(ConsoleEntry {
                kind,
                text: line.to_owned(),
            });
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

    /// Records a submitted line in the history (not twice in a row) and resets the position.
    pub fn record_history(&mut self, line: &str) {
        let line = line.trim();
        self.cursor = None;
        self.draft.clear();
        if line.is_empty() || self.history.last().is_some_and(|last| last == line) {
            return;
        }
        if self.history.len() >= MAX_CONSOLE_HISTORY {
            self.history.remove(0);
        }
        self.history.push(line.to_owned());
    }

    /// The up key: the previous line of the history. `current` is what is typed now, kept as the
    /// draft the down key comes back to.
    pub fn history_previous(&mut self, current: &str) -> Option<String> {
        if self.history.is_empty() {
            return None;
        }
        let next = match self.cursor {
            None => {
                self.draft = current.to_owned();
                self.history.len() - 1
            }
            Some(0) => 0,
            Some(at) => at - 1,
        };
        self.cursor = Some(next);
        self.history.get(next).cloned()
    }

    /// The down key: the next line of the history, then the draft.
    pub fn history_next(&mut self) -> Option<String> {
        let at = self.cursor?;
        if at + 1 < self.history.len() {
            self.cursor = Some(at + 1);
            self.history.get(at + 1).cloned()
        } else {
            self.cursor = None;
            Some(std::mem::take(&mut self.draft))
        }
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

/// A single editable line with a caret in bytes, for the inline inputs of the debug widgets (the
/// console, a watch, a breakpoint's condition). Always on character boundaries.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InputLine {
    pub text: String,
    pub caret: usize,
}

impl InputLine {
    pub fn with_text(text: impl Into<String>) -> Self {
        let text = text.into();
        let caret = text.len();
        Self { text, caret }
    }

    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    pub fn set(&mut self, text: impl Into<String>) {
        self.text = text.into();
        self.caret = self.text.len();
    }

    pub fn take(&mut self) -> String {
        self.caret = 0;
        std::mem::take(&mut self.text)
    }

    /// Inserts typed or pasted text at the caret; control characters and line breaks go.
    pub fn insert(&mut self, incoming: &str) {
        let clean: String = incoming
            .chars()
            .map(|c| if matches!(c, '\n' | '\r' | '\t') { ' ' } else { c })
            .filter(|c| !c.is_control())
            .collect();
        if clean.is_empty() {
            return;
        }
        self.text.insert_str(self.caret, &clean);
        self.caret += clean.len();
    }

    pub fn backspace(&mut self) {
        if self.caret == 0 {
            return;
        }
        let start = self.previous_boundary(self.caret);
        self.text.replace_range(start..self.caret, "");
        self.caret = start;
    }

    pub fn delete(&mut self) {
        if self.caret >= self.text.len() {
            return;
        }
        let end = self.next_boundary(self.caret);
        self.text.replace_range(self.caret..end, "");
    }

    pub fn left(&mut self) {
        self.caret = self.previous_boundary(self.caret);
    }

    pub fn right(&mut self) {
        self.caret = self.next_boundary(self.caret);
    }

    pub fn home(&mut self) {
        self.caret = 0;
    }

    pub fn end(&mut self) {
        self.caret = self.text.len();
    }

    fn previous_boundary(&self, from: usize) -> usize {
        self.text[..from]
            .char_indices()
            .next_back()
            .map_or(0, |(i, _)| i)
    }

    fn next_boundary(&self, from: usize) -> usize {
        self.text[from..]
            .chars()
            .next()
            .map_or(self.text.len(), |c| from + c.len_utf8())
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

    #[test]
    fn history_comes_back_to_the_draft() {
        let mut console = DebugConsole::new();
        console.record_history("a");
        console.record_history("b");
        assert_eq!(console.history_previous("dra").as_deref(), Some("b"));
        assert_eq!(console.history_previous("dra").as_deref(), Some("a"));
        assert_eq!(console.history_next().as_deref(), Some("b"));
        assert_eq!(console.history_next().as_deref(), Some("dra"));
    }

    #[test]
    fn input_edits_on_character_boundaries() {
        let mut line = InputLine::with_text("héllo");
        line.left();
        line.backspace();
        assert_eq!(line.text, "hélo");
        line.insert("é\n");
        assert_eq!(line.text, "hélé o");
    }
}
