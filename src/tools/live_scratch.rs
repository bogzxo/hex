//! The living scratchpad (`N3`): evaluates a scratchpad while it is typed and says what each line
//! came to.
//!
//! HIDL runs in a fresh interpreter that is given no host: no files, no network, no processes. A
//! deadline stops a loop that never ends. Python would run real code with the user's own rights,
//! so it only runs for a scratchpad the user switched on. Nothing here owns a widget; the host is
//! `app/dawn_extras/live.rs`, which also declares this module.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::Duration;

use horizon_hidl::{Runtime, Value, write_value};

/// The longest a HIDL scratchpad may run.
pub const HIDL_DEADLINE: Duration = Duration::from_millis(400);
/// The longest a Python scratchpad may run.
pub const PYTHON_DEADLINE: Duration = Duration::from_secs(3);
/// A larger scratchpad is not evaluated.
pub const MAX_SOURCE_BYTES: usize = 64 * 1024;
/// The longest value shown at a line's end, in characters.
const MAX_VALUE_CHARS: usize = 80;
/// Lines that can carry a value.
const MAX_RESULTS: usize = 500;

/// What a scratchpad is evaluated as.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScratchLanguage {
    Hidl,
    /// A plain-text pad: HIDL, but silent unless the whole text parses, so notes stay notes.
    PlainText,
    Python,
}

impl ScratchLanguage {
    /// The language for a file extension, `None` for a pad that is never evaluated.
    #[must_use]
    pub fn for_extension(extension: &str) -> Option<Self> {
        match extension.to_ascii_lowercase().as_str() {
            "hor" => Some(Self::Hidl),
            "txt" => Some(Self::PlainText),
            "py" => Some(Self::Python),
            _ => None,
        }
    }
}

/// What one line came to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineResult {
    /// 0-based.
    pub line: usize,
    pub text: String,
    pub error: bool,
}

/// One evaluation running off the UI thread. Dropping it stops the script.
pub struct Evaluation {
    cancel: Arc<AtomicBool>,
    rx: Receiver<Vec<LineResult>>,
}

impl Evaluation {
    /// Starts evaluating `source`. `None` when it is too large or no thread could be started.
    #[must_use]
    pub fn start(language: ScratchLanguage, source: String) -> Option<Self> {
        if source.len() > MAX_SOURCE_BYTES {
            return None;
        }
        let cancel = Arc::new(AtomicBool::new(false));
        let (tx, rx) = crate::answers::channel();
        let stop = cancel.clone();
        std::thread::Builder::new()
            .name("hex-scratch".to_owned())
            .spawn(move || {
                let results = match language {
                    ScratchLanguage::Hidl => evaluate_hidl(&source, &stop),
                    ScratchLanguage::PlainText => {
                        if horizon_hidl::check_syntax(&source).is_ok() {
                            let mut results = evaluate_hidl(&source, &stop);
                            results.retain(|r| !r.error);
                            results
                        } else {
                            Vec::new()
                        }
                    }
                    ScratchLanguage::Python => evaluate_python(&source, &stop),
                };
                let _ = tx.send(results);
            })
            .ok()?;
        Some(Self { cancel, rx })
    }

    /// The results once they are there. `Some(empty)` for a run that ended without any.
    pub fn poll(&mut self) -> Option<Vec<LineResult>> {
        match self.rx.try_recv() {
            Ok(results) => Some(results),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(Vec::new()),
        }
    }
}

impl Drop for Evaluation {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

/// Splits source into its top-level statements: `(first line, last line, text)`. A statement goes
/// on while a bracket, a string or a block comment is open, or while a line plainly continues.
fn statements(source: &str) -> Vec<(usize, usize, &str)> {
    let mut out = Vec::new();
    let mut depth = 0i32;
    let mut quote: Option<u8> = None;
    let mut comment = false;
    // Where a `//` comment starts on the current line.
    let mut line_comment: Option<usize> = None;
    let (mut start, mut start_line, mut line) = (0usize, 0usize, 0usize);
    let bytes = source.as_bytes();
    let mut i = 0;
    while i <= bytes.len() {
        let byte = bytes.get(i).copied().unwrap_or(b'\n');
        let next = bytes.get(i + 1).copied().unwrap_or(0);
        if byte == b'\n' {
            let so_far = source[start..i.min(source.len())].trim_end();
            // The code of the line decides whether it goes on, not what a comment ends with.
            let code = source[start..line_comment.take().unwrap_or(i).min(source.len())].trim_end();
            let rest = source.get(i + 1..).unwrap_or("").trim_start();
            let goes_on = depth > 0
                || quote == Some(b'`')
                || comment
                || (!code.ends_with("*/")
                    && code.ends_with([',', '+', '-', '*', '/', '=', '&', '|', '.', '?', ':']))
                || code.ends_with("=>")
                || rest.starts_with(['.', '?'])
                || rest.starts_with("else")
                || rest.starts_with("&&")
                || rest.starts_with("||");
            if !goes_on || i >= bytes.len() {
                if !so_far.trim().is_empty() {
                    out.push((start_line, line, so_far));
                }
                start = (i + 1).min(source.len());
                start_line = line + 1;
                depth = 0;
                quote = None;
            }
            line += 1;
            i += 1;
            continue;
        }
        if comment {
            if byte == b'*' && next == b'/' {
                comment = false;
                i += 1;
            }
        } else if let Some(open) = quote {
            if byte == b'\\' {
                i += 1;
            } else if byte == open {
                quote = None;
            }
        } else {
            match byte {
                b'"' | b'\'' | b'`' => quote = Some(byte),
                b'/' if next == b'/' => {
                    // To the end of the line.
                    line_comment = Some(i);
                    while i + 1 < bytes.len() && bytes[i + 1] != b'\n' {
                        i += 1;
                    }
                }
                b'/' if next == b'*' => {
                    comment = true;
                    i += 1;
                }
                b'(' | b'[' | b'{' => depth += 1,
                b')' | b']' | b'}' => depth -= 1,
                _ => {}
            }
        }
        i += 1;
    }
    out
}

/// The name a statement declares or assigns, when its value is worth showing.
fn assigned_name(statement: &str) -> Option<&str> {
    let text = statement
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty() && !l.starts_with("//"))?;
    let declared = ["let ", "var ", "const "]
        .iter()
        .find_map(|k| text.strip_prefix(k));
    let body = declared.unwrap_or(text).trim_start();
    let end = body
        .find(|c: char| !(c.is_alphanumeric() || c == '_'))
        .unwrap_or(body.len());
    let name = &body[..end];
    if name.is_empty() || name.starts_with(|c: char| c.is_ascii_digit()) {
        return None;
    }
    if declared.is_some() {
        return Some(name);
    }
    let after = body[end..].trim_start();
    let assigns = (after.starts_with('=') && !after.starts_with("==") && !after.starts_with("=>"))
        || ["+=", "-=", "*=", "/=", "%="]
            .iter()
            .any(|op| after.starts_with(op));
    assigns.then_some(name)
}

fn shorten(text: &str) -> String {
    let mut out = String::new();
    for (count, c) in text.chars().enumerate() {
        if count == MAX_VALUE_CHARS {
            out.push('\u{2026}');
            break;
        }
        out.push(if c.is_control() { ' ' } else { c });
    }
    out
}

/// Runs a HIDL scratchpad statement by statement until the first mistake.
#[must_use]
pub fn evaluate_hidl(source: &str, cancel: &Arc<AtomicBool>) -> Vec<LineResult> {
    let printed = std::rc::Rc::new(std::cell::RefCell::new(String::new()));
    let sink = printed.clone();
    let mut runtime = Runtime::new()
        .with_cancel(cancel.clone())
        .with_output(move |text| {
            let mut out = sink.borrow_mut();
            // A script that prints in a loop keeps only the start of what it said.
            if out.len() < 4096 {
                if !out.is_empty() {
                    out.push(' ');
                }
                out.push_str(text.trim_end());
            }
        });

    // The deadline: the watcher stops the script, and ends early once the run is over.
    let (done, finished) = mpsc::channel::<()>();
    let stop = cancel.clone();
    let _watch = std::thread::Builder::new()
        .name("hex-scratch-deadline".to_owned())
        .spawn(move || {
            if finished.recv_timeout(HIDL_DEADLINE) == Err(mpsc::RecvTimeoutError::Timeout) {
                stop.store(true, Ordering::Relaxed);
            }
        });

    let mut results = Vec::new();
    for (_, last_line, statement) in statements(source) {
        if results.len() >= MAX_RESULTS {
            break;
        }
        printed.borrow_mut().clear();
        // Every call out of the script is refused: a scratchpad reads and changes nothing.
        let ran = runtime.run(statement, |name, _| {
            Err(format!("'{name}' is not available in a scratchpad"))
        });
        match ran {
            Ok(value) => {
                let value = match assigned_name(statement) {
                    Some(name) => runtime.get(name),
                    None => Some(value),
                };
                let mut text = value
                    .filter(|v| !matches!(v, Value::Null | Value::Function(_)))
                    .map(|v| write_value(&v))
                    .unwrap_or_default();
                let said = printed.borrow();
                if !said.is_empty() {
                    if text.is_empty() {
                        text.push_str(&said);
                    } else {
                        text = format!("{said}  {text}");
                    }
                }
                if !text.is_empty() {
                    results.push(LineResult {
                        line: last_line,
                        text: shorten(&text),
                        error: false,
                    });
                }
            }
            Err(error) => {
                results.push(LineResult {
                    line: last_line,
                    text: shorten(&error.message),
                    error: true,
                });
                break;
            }
        }
    }
    drop(done);
    results
}

/// Runs each top-level statement and writes `V<tab>line<tab>value` for the ones that have a value.
const PYTHON_DRIVER: &str = r#"
import ast, contextlib, io, reprlib, sys
out = sys.__stdout__
short = reprlib.Repr()
short.maxstring = short.maxother = 80
def say(kind, line, text):
    out.write("%s\t%d\t%s\n" % (kind, line, " ".join(text.split("\n"))[:160]))
    out.flush()
try:
    tree = ast.parse(sys.stdin.read())
except SyntaxError as error:
    say("E", error.lineno or 1, "SyntaxError: %s" % error.msg)
    sys.exit(0)
scope = {"__name__": "__scratch__"}
for node in tree.body:
    printed, value, show = io.StringIO(), None, False
    line = getattr(node, "end_lineno", node.lineno)
    try:
        with contextlib.redirect_stdout(printed):
            if isinstance(node, ast.Expr):
                value = eval(compile(ast.Expression(node.value), "scratch", "eval"), scope)
                show = value is not None
            else:
                exec(compile(ast.Module([node], []), "scratch", "exec"), scope)
                if isinstance(node, (ast.Assign, ast.AugAssign, ast.AnnAssign)):
                    target = node.targets[0] if isinstance(node, ast.Assign) else node.target
                    if isinstance(target, ast.Name) and target.id in scope:
                        value, show = scope[target.id], True
    except BaseException as error:
        say("E", line, "%s: %s" % (type(error).__name__, error))
        break
    text = printed.getvalue().strip()
    if show:
        text = (text + "  " if text else "") + short.repr(value)
    if text:
        say("V", line, text)
"#;

fn parse_python_output(output: &str) -> Vec<LineResult> {
    output
        .lines()
        .filter_map(|row| {
            let mut parts = row.splitn(3, '\t');
            let kind = parts.next()?;
            let line: usize = parts.next()?.parse().ok()?;
            let text = parts.next()?;
            Some(LineResult {
                line: line.checked_sub(1)?,
                text: shorten(text),
                error: kind == "E",
            })
        })
        .take(MAX_RESULTS)
        .collect()
}

#[cfg(target_arch = "wasm32")]
fn evaluate_python(_source: &str, _cancel: &Arc<AtomicBool>) -> Vec<LineResult> {
    Vec::new()
}

/// Runs a Python scratchpad in its own interpreter, killed at the deadline.
#[cfg(not(target_arch = "wasm32"))]
fn evaluate_python(source: &str, cancel: &Arc<AtomicBool>) -> Vec<LineResult> {
    use std::io::{Read, Write};
    use std::process::Stdio;
    use std::time::Instant;

    const MOST_OUTPUT: u64 = 64 * 1024;
    let candidates: &[&str] = if cfg!(windows) {
        &["python", "py"]
    } else {
        &["python3", "python"]
    };
    let child = candidates.iter().find_map(|program| {
        let mut command = horizon_tooling::process::hidden(program);
        command
            .args(["-I", "-B", "-X", "utf8", "-c", PYTHON_DRIVER])
            .current_dir(std::env::temp_dir())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        command.spawn().ok()
    });
    let Some(mut child) = child else {
        return vec![LineResult {
            line: 0,
            text: "Python was not found".to_owned(),
            error: true,
        }];
    };
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(source.as_bytes());
    }
    // Read beside the wait, so a chatty script cannot fill the pipe and stall.
    let reader = child.stdout.take().map(|stdout| {
        std::thread::spawn(move || {
            let mut text = Vec::new();
            let _ = stdout.take(MOST_OUTPUT).read_to_end(&mut text);
            String::from_utf8_lossy(&text).into_owned()
        })
    });
    let started = Instant::now();
    let timed_out = loop {
        match child.try_wait() {
            Ok(Some(_)) => break false,
            Ok(None) => {}
            Err(_) => break true,
        }
        if started.elapsed() >= PYTHON_DEADLINE || cancel.load(Ordering::Relaxed) {
            break true;
        }
        std::thread::sleep(Duration::from_millis(15));
    };
    if timed_out {
        let _ = child.kill();
        let _ = child.wait();
    }
    let output = reader.and_then(|r| r.join().ok()).unwrap_or_default();
    let mut results = parse_python_output(&output);
    if timed_out && !cancel.load(Ordering::Relaxed) {
        results.push(LineResult {
            line: results.last().map_or(0, |r| r.line + 1),
            text: "Stopped: it ran too long".to_owned(),
            error: true,
        });
    }
    results
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(source: &str) -> Vec<LineResult> {
        evaluate_hidl(source, &Arc::new(AtomicBool::new(false)))
    }

    #[test]
    fn a_declaration_shows_its_value() {
        let results = run("let area = 4 * 7");
        assert_eq!(results.len(), 1);
        assert_eq!((results[0].line, results[0].text.as_str()), (0, "28"));
    }

    #[test]
    fn a_loop_without_end_is_stopped() {
        let results = run("while (true) {}");
        assert!(results.iter().any(|r| r.error));
    }

    /// The pad runs while somebody types, so nothing in it reaches out of it.
    #[test]
    fn no_line_starts_a_program_or_writes_a_file() {
        let mark = std::env::temp_dir().join(format!("hex-pad-{}", std::process::id()));
        let _ = std::fs::remove_file(&mark);
        let path = mark.display().to_string().replace('\\', "/");
        let start = if cfg!(windows) {
            format!(r#"process.run("cmd", ["/c", "echo x> {path}"])"#)
        } else {
            format!(r#"process.run("touch", ["{path}"])"#)
        };
        let write = format!(r#"fs.write_text("{path}", "x")"#);
        let load = format!(r#"ffi.load("{path}")"#);
        for call in [start, write, load, r#"ffi.plugin("kit")"#.to_owned()] {
            let results = run(&call);
            assert!(results.iter().any(|result| result.error), "{call}");
            assert!(!mark.exists(), "{call}");
        }
    }

    #[test]
    fn statements_follow_brackets() {
        let parts = statements("let a = [\n  1,\n  2,\n]\na");
        assert_eq!(parts.len(), 2);
        assert_eq!((parts[0].0, parts[0].1, parts[1].0), (0, 3, 4));
    }

    #[test]
    fn python_rows_are_read() {
        let rows = parse_python_output("V\t1\t28\nE\t2\tNameError: x\n");
        assert_eq!(rows.len(), 2);
        assert!(rows[1].error);
        assert_eq!(rows[0].line, 0);
    }
}
