//! Task execution routing and terminal problem tracking, ported from C#
//! `TaskTerminalLaunch.cs`, `DawnScene.TaskTerminal.cs`, and `DawnScene.TerminalProblems.cs`.

use std::path::Path;

use horizon_terminal::problems::Problem;
use horizon_terminal::profiles::{ProfileKind, TerminalProfile};

use super::tab::TerminalTabId;

/// Sentinel stored in [`TaskWatch::before_finished`] when a task runs as its own process
/// whose exit code comes directly from the child process instead of OSC 133 marks.
pub const PROCESS_EXIT: u32 = u32::MAX;

/// Startup window given to an interactive shell to emit shell integration marks before
/// falling back to a direct task process (matches C# `TaskShellStartupMs = 8000`).
pub const TASK_SHELL_STARTUP_SECS: f32 = 8.0;

/// Decision produced by [`choose_task_route`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TaskRoute {
    /// Keep waiting for shell integration marks until the deadline expires.
    Wait,
    /// Run the command inside the interactive shell.
    Interactive,
    /// Replace the shell with a direct task process so its exit code is reliable.
    Process,
}

/// Mirrors C# `TaskTerminalLaunch.Choose`.
#[must_use]
pub fn choose_task_route(marks_seen: bool, at_prompt: bool, deadline_reached: bool) -> TaskRoute {
    if marks_seen && (at_prompt || deadline_reached) {
        return TaskRoute::Interactive;
    }
    if deadline_reached {
        TaskRoute::Process
    } else {
        TaskRoute::Wait
    }
}

/// Mirrors C# `TaskTerminalLaunch.IsRunning`.
#[must_use]
pub fn is_task_running(
    transport_running: bool,
    finished_count: u32,
    before_finished: u32,
    at_prompt: bool,
) -> bool {
    transport_running && (finished_count <= before_finished || !at_prompt)
}

/// Classifies a profile's shell family (`"powershell"`, `"cmd"`, `"wsl"`, `"bash"`, `"zsh"`, `"fish"`, `"sh"`).
#[must_use]
pub fn shell_kind_of(profile: &TerminalProfile) -> &'static str {
    let id = profile.id.to_ascii_lowercase();
    let cmd = profile.command.to_ascii_lowercase();
    if id.starts_with("wsl:") || cmd.contains("wsl.exe") {
        "wsl"
    } else if id.contains("pwsh")
        || id.contains("powershell")
        || cmd.contains("pwsh")
        || cmd.contains("powershell")
    {
        "powershell"
    } else if id == "cmd" || cmd.contains("cmd.exe") {
        "cmd"
    } else if id.contains("zsh") || cmd.contains("zsh") {
        "zsh"
    } else if id.contains("fish") || cmd.contains("fish") {
        "fish"
    } else if id.contains("bash") || cmd.contains("bash") {
        "bash"
    } else {
        "sh"
    }
}

/// Reason why a profile cannot deliver OSC 133 marks for interactive task tracking, if any.
#[must_use]
pub fn missing_marks_reason(profile: &TerminalProfile, shell_integration: bool) -> Option<&'static str> {
    if profile.kind != ProfileKind::Shell {
        return Some("the profile is not an interactive shell");
    }
    if !shell_integration {
        return Some("shell integration is disabled");
    }
    match shell_kind_of(profile) {
        "powershell" | "bash" | "zsh" | "cmd" => None,
        "wsl" => Some("WSL shell integration is not guaranteed"),
        _ => Some("the shell does not advertise integration marks"),
    }
}

/// Builds `(program, args)` to execute `command` directly via `profile` without double-shell
/// parsing surprises, mirroring C# `TaskTerminalLaunch.Command`.
///
/// For PowerShell, uses `-EncodedCommand` with UTF-16LE base64 and preserves `$LASTEXITCODE`.
#[must_use]
pub fn build_task_command(profile: &TerminalProfile, command: &str) -> (String, Vec<String>) {
    let base = profile.process_config(None).ok();
    let program = base
        .as_ref()
        .map(|cfg| cfg.command.clone())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| profile.command.clone());

    match shell_kind_of(profile) {
        "powershell" => {
            let script = format!(
                "$global:LASTEXITCODE = 0\n{command}\nif ($?) {{ exit 0 }}\nif ($LASTEXITCODE -ne 0) {{ exit $LASTEXITCODE }}\nexit 1"
            );
            let encoded = encode_utf16_le_base64(&script);
            (
                program,
                vec![
                    "-NoLogo".to_owned(),
                    "-NonInteractive".to_owned(),
                    "-EncodedCommand".to_owned(),
                    encoded,
                ],
            )
        }
        "cmd" => (
            program,
            vec!["/s".to_owned(), "/c".to_owned(), command.to_owned()],
        ),
        "wsl" => {
            let mut args = base.map(|cfg| cfg.args).unwrap_or_default();
            args.extend([
                "--exec".to_owned(),
                "bash".to_owned(),
                "-c".to_owned(),
                command.to_owned(),
            ]);
            (program, args)
        }
        _ => (program, vec!["-c".to_owned(), command.to_owned()]),
    }
}

/// Standard base64 encoder for UTF-16LE PowerShell `-EncodedCommand` payloads (no extra dependency).
fn encode_utf16_le_base64(input: &str) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut bytes = Vec::with_capacity(input.len() * 2);
    for unit in input.encode_utf16() {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = u32::from(chunk[0]);
        let b1 = if chunk.len() > 1 { u32::from(chunk[1]) } else { 0 };
        let b2 = if chunk.len() > 2 { u32::from(chunk[2]) } else { 0 };
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((triple >> 18) & 0x3F) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3F) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((triple >> 6) & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(triple & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

/// A problem emitted by a terminal build/task matcher, mirroring C# `HexProblem`.
/// `line` and `column` are 0-based for editor diagnostics.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TerminalProblem {
    pub path: String,
    pub line: usize,
    pub column: usize,
    pub message: String,
    pub warning: bool,
    pub matcher: String,
}

impl TerminalProblem {
    /// Converts a 1-based `horizon_terminal::problems::Problem` into a normalized 0-based
    /// [`TerminalProblem`] with compiler codes formatted after the message (`msg (CS1061)`).
    #[must_use]
    pub fn from_horizon(problem: Problem, base_folder: Option<&str>) -> Self {
        let resolved = resolve_problem_path(&problem.file, base_folder);
        Self {
            path: resolved,
            line: problem.line.saturating_sub(1),
            column: problem.column.saturating_sub(1),
            message: code_after(&problem.message),
            warning: problem.warning,
            matcher: problem.matcher,
        }
    }

    /// True if `other` represents the same diagnostic (path compared platform-appropriately).
    #[must_use]
    pub fn same_as(&self, other: &Self) -> bool {
        self.line == other.line
            && self.column == other.column
            && self.warning == other.warning
            && self.message == other.message
            && same_path(&self.path, &other.path)
    }
}

/// Mirrors C# `DawnScene.CodeAfter`: rewrites `"CS1061: msg"` into `"msg (CS1061)"`.
#[must_use]
pub fn code_after(message: &str) -> String {
    let Some((code, rest)) = message.split_once(": ") else {
        return message.to_owned();
    };
    if is_compiler_code(code) && !rest.is_empty() {
        format!("{rest} ({code})")
    } else {
        message.to_owned()
    }
}

/// Mirrors C# `DawnScene.CodeOf`: extracts trailing `"(CS0029)"` diagnostic code if present.
#[must_use]
pub fn code_of(message: &str) -> &str {
    let trimmed = message.trim_end();
    let Some(without_close) = trimmed.strip_suffix(')') else {
        return "";
    };
    let Some(open) = without_close.rfind('(') else {
        return "";
    };
    let candidate = &without_close[open + 1..];
    if is_compiler_code(candidate) {
        candidate
    } else {
        ""
    }
}

fn is_compiler_code(code: &str) -> bool {
    let letters_end = code
        .find(|c: char| !c.is_ascii_alphabetic())
        .unwrap_or(code.len());
    letters_end > 0
        && letters_end < code.len()
        && code[letters_end..].bytes().all(|b| b.is_ascii_digit())
}

fn resolve_problem_path(raw: &str, base_folder: Option<&str>) -> String {
    let path = Path::new(raw);
    if path.is_absolute() {
        return raw.to_owned();
    }
    if let Some(base) = base_folder.filter(|s| !s.is_empty()) {
        return Path::new(base).join(path).to_string_lossy().into_owned();
    }
    raw.to_owned()
}

/// Compares two file paths with separator normalization (and case-insensitively on Windows/macOS).
#[must_use]
pub fn same_path(a: &str, b: &str) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let insensitive = cfg!(any(windows, target_os = "macos"));
    a.chars().zip(b.chars()).all(|(ca, cb)| {
        let ca = if ca == '\\' { '/' } else { ca };
        let cb = if cb == '\\' { '/' } else { cb };
        if insensitive {
            ca.eq_ignore_ascii_case(&cb)
        } else {
            ca == cb
        }
    })
}

/// Tracks a running task inside a terminal tab until the shell reports completion or exits.
#[derive(Clone, Debug)]
pub struct TaskWatch {
    pub tab: TerminalTabId,
    pub key: Option<String>,
    pub before_finished: u32,
}

/// A text that goes to a shell as soon as it has started.
#[derive(Clone, Debug)]
pub struct WaitingText {
    pub tab: TerminalTabId,
    pub text: String,
    pub waited: f32,
}

/// Tracks a newly opened task shell waiting for OSC 133 marks before sending its command.
#[derive(Clone, Debug)]
pub struct PendingTask {
    pub tab: TerminalTabId,
    pub key: String,
    pub profile: TerminalProfile,
    pub folder: String,
    pub command: String,
    pub elapsed: f32,
    pub deadline: f32,
}
