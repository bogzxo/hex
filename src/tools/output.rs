//! Output channels and build/task problem extraction feeding the Problems panel.

use std::collections::{BTreeMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock};

use regex::Regex;
use serde::{Deserialize, Serialize};

use crate::bridge::{DiagnosticItem, Severity};

/// Default line retention per output channel.
pub const DEFAULT_MAX_LINES: usize = 4_000;

/// Built-in and custom output channel identifiers.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum OutputChannelId {
    Build,
    Tasks,
    LanguageServers,
    Debug,
    Problems,
    Custom(String),
}

impl OutputChannelId {
    pub fn label(&self) -> &str {
        match self {
            Self::Build => "Build",
            Self::Tasks => "Tasks",
            Self::LanguageServers => "Language Servers",
            Self::Debug => "Debug",
            Self::Problems => "Problems",
            Self::Custom(name) => name.as_str(),
        }
    }
}

/// Stream category of an output line.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum OutputStream {
    Stdout,
    Stderr,
    Console,
    System,
}

/// One retained line inside an [`OutputChannel`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutputLine {
    pub seq: u64,
    pub text: String,
    pub is_error: bool,
    pub stream: OutputStream,
}

/// Bounded ring buffer of lines for one output channel.
#[derive(Debug, Clone)]
pub struct OutputChannel {
    id: OutputChannelId,
    /// Shared with the panel that shows them.
    lines: VecDeque<Arc<OutputLine>>,
    max_lines: usize,
    next_seq: u64,
    revision: u64,
    /// The number of the line that a program hasn't ended yet, and where it comes from.
    open: Option<(u64, OutputStream)>,
}

impl OutputChannel {
    pub fn new(id: OutputChannelId, max_lines: usize) -> Self {
        Self {
            id,
            lines: VecDeque::new(),
            max_lines: max_lines.max(1),
            next_seq: 1,
            revision: 0,
            open: None,
        }
    }

    pub fn id(&self) -> &OutputChannelId {
        &self.id
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn len(&self) -> usize {
        self.lines.len()
    }

    pub fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }

    pub fn lines(&self) -> impl Iterator<Item = &OutputLine> {
        self.lines.iter().map(|line| &**line)
    }

    pub(crate) fn shared_lines(&self) -> &VecDeque<Arc<OutputLine>> {
        &self.lines
    }

    /// The number of the oldest line that is kept, or of the next one.
    pub(crate) fn first(&self) -> u64 {
        self.next_seq - self.lines.len() as u64
    }

    pub fn append_line(&mut self, text: impl Into<String>, stream: OutputStream, is_error: bool) {
        let raw = text.into();
        let normalized = raw.replace("\r\n", "\n").replace('\r', "\n");
        let mut pushed_any = false;
        for line in normalized.split('\n') {
            if line.is_empty() && pushed_any {
                continue;
            }
            let sanitized = sanitize_output_line(line);
            let seq = self.next_seq;
            self.next_seq = self.next_seq.saturating_add(1);
            if self.lines.len() >= self.max_lines {
                self.lines.pop_front();
            }
            self.lines.push_back(Arc::new(OutputLine {
                seq,
                text: sanitized,
                is_error,
                stream,
            }));
            pushed_any = true;
        }
        self.revision = self.revision.saturating_add(1);
    }

    /// Adds to the line that `stream` hasn't ended yet, or begins one, so that a line is there before its end is. After a line
    /// of somebody else it goes on in a new one.
    pub fn grow(&mut self, text: &str, stream: OutputStream, ends: bool) {
        let mut parts = text.split(['\r', '\n']).peekable();
        let is_one = !text.contains(['\r', '\n']);
        while let Some(part) = parts.next() {
            let goes_on = self.open == Some((self.next_seq - 1, stream));
            match self.lines.back_mut().filter(|_| goes_on) {
                Some(last) => Arc::make_mut(last).text.push_str(&sanitize_output_line(part)),
                None if !part.is_empty() || (is_one && ends) => self.append_line(part, stream, false),
                None => continue,
            }
            self.open = (parts.peek().is_none() && !ends).then_some((self.next_seq - 1, stream));
        }
        self.revision = self.revision.saturating_add(1);
    }

    pub fn append_text(&mut self, text: &str, stream: OutputStream, is_error: bool) {
        for line in text.replace("\r\n", "\n").replace('\r', "\n").split('\n') {
            if !line.is_empty() {
                self.append_line(line, stream, is_error);
            }
        }
    }

    pub fn clear(&mut self) {
        if !self.lines.is_empty() {
            self.lines.clear();
            self.revision = self.revision.saturating_add(1);
        }
    }

    pub fn joined_text(&self) -> String {
        let mut out = String::new();
        for (i, line) in self.lines.iter().enumerate() {
            if i > 0 {
                out.push('\n');
            }
            out.push_str(&line.text);
        }
        out
    }
}

pub(super) fn sanitize_output_line(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    for ch in line.chars() {
        match ch {
            '\t' => out.push_str("    "),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

/// Manages all output channels (Build, Tasks, Language Servers, Debug, custom).
#[derive(Debug, Clone)]
pub struct OutputManager {
    channels: BTreeMap<OutputChannelId, OutputChannel>,
    active: OutputChannelId,
    max_lines: usize,
}

impl Default for OutputManager {
    fn default() -> Self {
        Self::new(DEFAULT_MAX_LINES)
    }
}

impl OutputManager {
    pub fn new(max_lines: usize) -> Self {
        let mut channels = BTreeMap::new();
        for id in [
            OutputChannelId::Build,
            OutputChannelId::Tasks,
            OutputChannelId::LanguageServers,
            OutputChannelId::Debug,
        ] {
            channels.insert(id.clone(), OutputChannel::new(id, max_lines));
        }
        Self {
            channels,
            active: OutputChannelId::Build,
            max_lines: max_lines.max(1),
        }
    }

    pub fn active_channel(&self) -> &OutputChannelId {
        &self.active
    }

    pub fn set_active_channel(&mut self, id: OutputChannelId) {
        self.ensure_channel(&id);
        self.active = id;
    }

    pub fn channel_ids(&self) -> Vec<OutputChannelId> {
        self.channels.keys().cloned().collect()
    }

    pub(crate) fn channel_count(&self) -> usize {
        self.channels.len()
    }

    pub fn channel(&self, id: &OutputChannelId) -> Option<&OutputChannel> {
        self.channels.get(id)
    }

    pub fn channel_mut(&mut self, id: OutputChannelId) -> &mut OutputChannel {
        let max_lines = self.max_lines;
        self.channels
            .entry(id.clone())
            .or_insert_with(|| OutputChannel::new(id, max_lines))
    }

    pub fn append(
        &mut self,
        id: OutputChannelId,
        text: &str,
        stream: OutputStream,
        is_error: bool,
    ) {
        self.channel_mut(id).append_text(text, stream, is_error);
    }

    pub fn append_line(
        &mut self,
        id: OutputChannelId,
        text: impl Into<String>,
        stream: OutputStream,
        is_error: bool,
    ) {
        self.channel_mut(id).append_line(text, stream, is_error);
    }

    pub fn clear(&mut self, id: &OutputChannelId) {
        if let Some(ch) = self.channels.get_mut(id) {
            ch.clear();
        }
    }

    pub fn clear_all(&mut self) {
        for ch in self.channels.values_mut() {
            ch.clear();
        }
    }

    fn ensure_channel(&mut self, id: &OutputChannelId) {
        let max_lines = self.max_lines;
        self.channels
            .entry(id.clone())
            .or_insert_with(|| OutputChannel::new(id.clone(), max_lines));
    }
}

static RUST_HEADER: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"^(error|warning)(?:\[([A-Za-z0-9_-]+)\])?:\s*(.+)$").ok());
static RUST_PLACE: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"^\s*-->\s+(.+?):(\d+):(\d+)\s*$").ok());
static MSBUILD: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(
        r"^\s*(.+?)\((\d+)(?:,(\d+))?\):\s*(error|warning)\s*([A-Za-z0-9]+)?:\s*(.+?)(?:\s+\[.+\])?\s*$",
    )
    .ok()
});
static GCC_OR_GENERIC: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(
        r"^\s*([A-Za-z]:\\.+?|.+?):(\d+)(?::(\d+))?:\s*(?:(fatal error|error|warning|note):\s*)?(.+)$",
    )
    .ok()
});
static PYTHON_PLACE: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r#"^\s*File "(.+?)", line (\d+)"#).ok());

/// Extracts compiler/tool problems (rustc, dotnet/msbuild, gcc/clang, python, generic)
/// from raw build or task output text into 0-based `DiagnosticItem` entries.
pub fn extract_problems(text: &str, base_dir: Option<&Path>) -> Vec<DiagnosticItem> {
    let mut out = Vec::new();
    let mut pending_rust: Option<(bool, String)> = None;
    let mut pending_python: Option<(PathBuf, usize, Option<String>)> = None;

    for raw in text.replace("\r\n", "\n").split('\n') {
        let line = strip_ansi(raw);
        let trimmed = line.trim_end();

        // Rust two-line diagnostic: `error[E0308]: ...` followed by `  --> src/foo.rs:12:5`
        if let (Some(rh), Some(rp)) = (&*RUST_HEADER, &*RUST_PLACE) {
            if let Some(caps) = rp.captures(trimmed)
                && let Some((is_error, msg)) = pending_rust.take()
            {
                let path = resolve_path(&caps[1], base_dir);
                let lno = caps[2].parse::<usize>().unwrap_or(1).saturating_sub(1);
                let col = caps[3].parse::<usize>().unwrap_or(1).saturating_sub(1);
                out.push(DiagnosticItem {
                    length: 0,
                    path,
                    line: lno,
                    column: col,
                    message: msg,
                    severity: Severity::of(is_error),
                    source: String::new(),
                });
                continue;
            }
            if let Some(caps) = rh.captures(trimmed) {
                let is_error = caps[1].eq_ignore_ascii_case("error");
                let msg = match caps.get(2) {
                    Some(code) => format!("{} [{}]", caps[3].trim(), code.as_str()),
                    None => caps[3].trim().to_owned(),
                };
                pending_rust = Some((is_error, msg));
                continue;
            }
        }

        // Python traceback location: `  File "foo.py", line 10, in ...`
        // Track the innermost frame and attach the final exception summary line (e.g.
        // `ZeroDivisionError: division by zero`) rather than the indented source snippet.
        if let Some(pp) = &*PYTHON_PLACE {
            if let Some(caps) = pp.captures(trimmed) {
                let path = resolve_path(&caps[1], base_dir);
                let lno = caps[2].parse::<usize>().unwrap_or(1).saturating_sub(1);
                pending_python = Some((path, lno, None));
                continue;
            }
            if let Some((_, _, snippet)) = pending_python.as_mut() {
                let text = trimmed.trim();
                if text.is_empty() {
                    continue;
                }
                if trimmed.starts_with(' ') || trimmed.starts_with('\t') {
                    if snippet.is_none()
                        && !text
                            .chars()
                            .all(|c| matches!(c, '^' | '~' | '-' | ' ' | '\t'))
                    {
                        *snippet = Some(text.to_owned());
                    }
                    continue;
                }
                if let Some((path, lno, _)) = pending_python.take() {
                    out.push(DiagnosticItem {
                        length: 0,
                        path,
                        line: lno,
                        column: 0,
                        message: text.to_owned(),
                        severity: Severity::Error,
                        source: String::new(),
                    });
                    continue;
                }
            }
        }

        // MSBuild / dotnet: `path(line,col): error CS0103: message [proj]`
        if let Some(mb) = &*MSBUILD
            && let Some(caps) = mb.captures(trimmed)
        {
            let path = resolve_path(caps[1].trim(), base_dir);
            let lno = caps[2].parse::<usize>().unwrap_or(1).saturating_sub(1);
            let col = caps
                .get(3)
                .and_then(|c| c.as_str().parse::<usize>().ok())
                .unwrap_or(1)
                .saturating_sub(1);
            let is_error = caps[4].eq_ignore_ascii_case("error");
            let msg = match caps.get(5) {
                Some(code) if !code.as_str().is_empty() => {
                    format!("{} [{}]", caps[6].trim(), code.as_str())
                }
                _ => caps[6].trim().to_owned(),
            };
            out.push(DiagnosticItem {
                length: 0,
                path,
                line: lno,
                column: col,
                message: msg,
                severity: Severity::of(is_error),
                source: String::new(),
            });
            continue;
        }

        // gcc / clang / generic `file:line(:col): error|warning: message`
        if let Some(gg) = &*GCC_OR_GENERIC
            && let Some(caps) = gg.captures(trimmed)
        {
            let sev = caps.get(4).map(|m| m.as_str()).unwrap_or("");
            if sev.is_empty() {
                continue;
            }
            if sev.eq_ignore_ascii_case("note") {
                continue;
            }
            let path = resolve_path(caps[1].trim(), base_dir);
            let lno = caps[2].parse::<usize>().unwrap_or(1).saturating_sub(1);
            let col = caps
                .get(3)
                .and_then(|c| c.as_str().parse::<usize>().ok())
                .unwrap_or(1)
                .saturating_sub(1);
            let is_error =
                sev.eq_ignore_ascii_case("error") || sev.eq_ignore_ascii_case("fatal error");
            out.push(DiagnosticItem {
                length: 0,
                path,
                line: lno,
                column: col,
                message: caps[5].trim().to_owned(),
                severity: Severity::of(is_error),
                source: String::new(),
            });
        }
    }

    if let Some((path, lno, Some(snippet))) = pending_python {
        out.push(DiagnosticItem {
            length: 0,
            path,
            line: lno,
            column: 0,
            message: snippet,
            severity: Severity::Error,
            source: String::new(),
        });
    }

    out
}

/// Counts `(errors, warnings)` across a slice of `DiagnosticItem`; information and hints are
/// neither.
pub fn count_diagnostics(items: &[DiagnosticItem]) -> (usize, usize) {
    let count = |severity| {
        items
            .iter()
            .filter(|item| item.severity == severity)
            .count()
    };
    (count(Severity::Error), count(Severity::Warning))
}

/// Where a problem is and one way to say what it is: the compiler's code, or the bare first line of
/// the message. The path is the same whichever way it is spelled.
type ProblemKey = (std::rc::Rc<str>, usize, usize, bool, String);

/// The keys of `item`. Two sources say the same problem when one key is the same: `cargo check` as JSON
/// says `mismatched types [E0308]` where the terminal's matcher says `mismatched types (E0308)`, and a
/// language server may say no code at all.
fn problem_keys(item: &DiagnosticItem) -> impl Iterator<Item = ProblemKey> + use<> {
    let path: std::rc::Rc<str> = crate::vcs::path_key(&item.path).into();
    let (line, column) = (item.line, item.column);
    let first = item.message.lines().next().unwrap_or_default();
    let code = problem_code(first);
    let bare = match code {
        // The code goes with its brackets, and so does a leading `error[P002]:`.
        Some(code) => {
            let at = code.as_ptr() as usize - first.as_ptr() as usize;
            let before = first[..at - 1].trim();
            let after = first[at + code.len() + 1..].trim_start_matches([':', ' ']);
            match before {
                "error" | "warning" => after.to_owned(),
                _ => format!("{before} {after}"),
            }
        }
        None => first.to_owned(),
    };
    let code = code.map(|code| (path.clone(), line, column, true, code.to_owned()));
    code.into_iter()
        .chain([(path, line, column, false, bare.trim().to_owned())])
}

/// The code a compiler put in brackets in `message`, such as `E0308`, `CS1002` or `P002`.
fn problem_code(message: &str) -> Option<&str> {
    message.split(['[', '(']).skip(1).find_map(|rest| {
        let code = &rest[..rest.find([']', ')'])?];
        let digits = code.trim_start_matches(|c: char| c.is_ascii_uppercase());
        let letters = code.len() - digits.len();
        ((1..=6).contains(&letters)
            && digits.len() >= 3
            && digits.bytes().all(|b| b.is_ascii_digit()))
        .then_some(code)
    })
}

/// Merges LSP diagnostics and build/task problems, each problem once: a build's problem is left out
/// when a language server or an earlier build line already said it.
pub fn merge_diagnostics(lsp: &[DiagnosticItem], build: &[DiagnosticItem]) -> Vec<DiagnosticItem> {
    merge_owned_diagnostics(lsp.to_vec(), build)
}

/// [`merge_diagnostics`] without copying the diagnostics of the language servers.
pub(crate) fn merge_owned_diagnostics(
    lsp: Vec<DiagnosticItem>,
    build: &[DiagnosticItem],
) -> Vec<DiagnosticItem> {
    let first: Vec<bool> = {
        let mut seen = HashSet::with_capacity(lsp.len());
        let mut first: Vec<bool> = lsp.iter().map(|item| seen.insert(item)).collect();
        if !build.is_empty() {
            let mut keys: HashSet<ProblemKey> = lsp.iter().flat_map(problem_keys).collect();
            first.extend(build.iter().map(|item| {
                let new = !problem_keys(item).any(|key| keys.contains(&key));
                keys.extend(problem_keys(item));
                new
            }));
        }
        first
    };
    let mut merged: Vec<DiagnosticItem> = lsp
        .into_iter()
        .chain(build.iter().cloned())
        .zip(first)
        .filter_map(|(item, first)| first.then_some(item))
        .collect();
    merged.sort_by(|a, b| {
        a.severity
            .cmp(&b.severity)
            .then_with(|| a.path.cmp(&b.path))
            .then_with(|| a.line.cmp(&b.line))
            .then_with(|| a.column.cmp(&b.column))
    });
    merged
}

fn resolve_path(raw: &str, base_dir: Option<&Path>) -> PathBuf {
    let p = PathBuf::from(raw);
    if p.is_absolute() {
        p
    } else if let Some(base) = base_dir {
        base.join(p)
    } else {
        p
    }
}

pub(super) fn strip_ansi(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\x1b' && chars.peek() == Some(&'[') {
            let _ = chars.next();
            for next in chars.by_ref() {
                if ('@'..='~').contains(&next) {
                    break;
                }
            }
        } else {
            out.push(c);
        }
    }
    out
}

#[cfg(test)]
mod merge_tests {
    use super::*;

    fn item(path: &str, line: usize, column: usize, message: &str) -> DiagnosticItem {
        DiagnosticItem {
            length: 0,
            path: PathBuf::from(path),
            line,
            column,
            message: message.to_owned(),
            severity: Severity::Error,
            source: String::new(),
        }
    }

    #[test]
    fn a_line_is_there_before_the_program_ends_it() {
        let mut channel = OutputChannel::new(OutputChannelId::Tasks, 4);
        let (out, error) = (OutputStream::Stdout, OutputStream::Stderr);
        let mut seen = channel.revision();
        let mut says = |text: &str, stream, ends, expected: &str| {
            channel.grow(text, stream, ends);
            assert_eq!(channel.joined_text(), expected);
            assert_ne!(std::mem::replace(&mut seen, channel.revision()), channel.revision());
        };
        says("step 1", out, false, "step 1");
        says("step 2", out, false, "step 1step 2");
        says("a warning", error, true, "step 1step 2\na warning");
        says("step 3", out, false, "step 1step 2\na warning\nstep 3");
        says("", out, true, "step 1step 2\na warning\nstep 3");
        says("", out, true, "step 1step 2\na warning\nstep 3\n");
        says("10 %\r20 %", out, false, "step 3\n\n10 %\n20 %");
        channel.clear();
        channel.grow("after that", out, false);
        assert_eq!((channel.joined_text().as_str(), channel.first()), ("after that", 7));
    }

    #[test]
    fn an_error_said_by_the_server_the_build_and_the_terminal_counts_once() {
        let server = item("C:\\ws\\src\\main.rs", 3, 17, "mismatched types\nexpected `i32`");
        let build = item("C:\\ws\\src\\main.rs", 3, 17, "mismatched types [E0308]");
        let terminal = item("C:\\ws\\src\\main.rs", 3, 17, "mismatched types (E0308)");
        let merged = merge_diagnostics(&[build.clone()], &[terminal.clone()]);
        assert_eq!(merged, [build.clone()]);
        assert_eq!(count_diagnostics(&merged), (1, 0));
        assert_eq!(merge_diagnostics(&[], &[build.clone(), terminal.clone()]), [build.clone()]);
        assert_eq!(merge_diagnostics(&[server.clone()], &[build, terminal]), [server]);
        let hidl = item("a.hor", 1, 2, "Expected ';'");
        let typed = item("a.hor", 1, 2, "error[P002]: Expected ';'");
        assert_eq!(merge_diagnostics(&[hidl.clone()], &[typed]), [hidl]);
    }

    #[test]
    fn different_problems_all_stay() {
        let all = [
            item("a.rs", 1, 0, "mismatched types [E0308]"),
            item("a.rs", 1, 0, "cannot find value `x` [E0425]"),
            item("a.rs", 1, 4, "mismatched types [E0308]"),
            item("a.rs", 2, 0, "mismatched types [E0308]"),
            item("b.rs", 1, 0, "mismatched types [E0308]"),
            item("b.rs", 9, 0, "call to foo(a) failed"),
            item("b.rs", 9, 0, "call to foo(b) failed"),
        ];
        assert_eq!(merge_diagnostics(&[], &all).len(), all.len());
    }

    #[test]
    fn only_a_compilers_code_is_a_code() {
        assert_eq!(problem_code("mismatched types [E0308]"), Some("E0308"));
        assert_eq!(problem_code("error (x) in f(y) (CS1002)"), Some("CS1002"));
        assert_eq!(problem_code("error[P002]: Expected ';'"), Some("P002"));
        assert_eq!(problem_code("takes (i32) and [u8]"), None);
        assert_eq!(problem_code("open ( only"), None);
    }
}
