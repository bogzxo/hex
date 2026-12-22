//! Running the code cells of a notebook (C# `NotebookRun`, `Kernel`, `KernelSpecs`). Hex's C#
//! speaks the Jupyter wire protocol to any kernel; this port runs **Python** cells in a Python
//! subprocess of its own that keeps one namespace for the whole notebook, like a kernel does, and
//! answers in JSON lines: streams as they are printed, the value of a last expression, an error
//! with its traceback, and when the cell is done. [`apply_event`] turns those into the outputs
//! nbformat has, so what is saved is what Jupyter would have saved.
//!
//! Nothing starts a process until [`Kernel::start`] is called (Run Cell, Run All), and
//! [`Kernel::poll`] never blocks: the host drains it once a frame.

use std::io::{self, BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::thread;

use serde_json::{Value, json};

use super::model::NotebookCell;

/// The program of the driver: reads `{"cell", "code"}` lines on stdin and answers in JSON lines
/// on the real stdout, with `print` and the standard error going to it as streams. The last
/// expression of a cell is its result, as in IPython.
const DRIVER: &str = r##"
import sys, json, ast, traceback
_real_out = sys.stdout
_real_in = sys.stdin
_current = [None]
def _send(obj):
    _real_out.write(json.dumps(obj) + "\n")
    _real_out.flush()
class _Stream:
    def __init__(self, name):
        self.name = name
    def write(self, text):
        if text:
            _send({"cell": _current[0], "kind": "stream", "name": self.name, "text": text})
        return len(text)
    def flush(self):
        pass
    def isatty(self):
        return False
class _Empty:
    def read(self, *args):
        return ""
    def readline(self, *args):
        return ""
    def __iter__(self):
        return iter(())
sys.stdout = _Stream("stdout")
sys.stderr = _Stream("stderr")
sys.stdin = _Empty()
_ns = {"__name__": "__main__", "__builtins__": __builtins__}
_count = 0
_send({"kind": "ready", "version": sys.version.split()[0]})
for _line in _real_in:
    _line = _line.strip()
    if not _line:
        continue
    try:
        _req = json.loads(_line)
    except ValueError:
        continue
    _current[0] = _req.get("cell")
    _count += 1
    try:
        _tree = ast.parse(_req.get("code", ""), "<cell>", "exec")
        _last = None
        if _tree.body and isinstance(_tree.body[-1], ast.Expr):
            _last = ast.Expression(_tree.body.pop().value)
        exec(compile(_tree, "<cell>", "exec"), _ns)
        if _last is not None:
            _value = eval(compile(_last, "<cell>", "eval"), _ns)
            if _value is not None:
                _ns["_"] = _value
                _data = {"text/plain": repr(_value)}
                _html = getattr(_value, "_repr_html_", None)
                if callable(_html):
                    try:
                        _text = _html()
                        if _text:
                            _data["text/html"] = _text
                    except Exception:
                        pass
                _send({"cell": _current[0], "kind": "result", "data": _data, "count": _count})
    except BaseException:
        _etype, _evalue, _tb = sys.exc_info()
        _frames = _tb.tb_next if _tb is not None else None
        _lines = "".join(traceback.format_exception(_etype, _evalue, _frames)).splitlines()
        _send({"cell": _current[0], "kind": "error", "ename": _etype.__name__, "evalue": str(_evalue), "traceback": _lines})
    _send({"cell": _current[0], "kind": "done", "count": _count})
    _current[0] = None
"##;

/// How to start Python: a program and the arguments that go before `-u -c <driver>`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PythonCommand {
    pub program: String,
    pub prefix: Vec<String>,
}

impl PythonCommand {
    /// What a settings file says (`python`, `C:\Python312\python.exe`).
    #[must_use]
    pub fn new(program: impl Into<String>) -> Self {
        Self {
            program: program.into(),
            prefix: Vec::new(),
        }
    }

    /// The first Python that answers `--version`: `python3`, `python`, and `py -3`.
    #[must_use]
    pub fn discover() -> Option<Self> {
        let candidates: [(&str, Vec<String>); 3] = [
            ("python3", vec![]),
            ("python", vec![]),
            ("py", vec!["-3".to_owned()]),
        ];
        candidates.into_iter().find_map(|(program, prefix)| {
            let mut command = Command::new(program);
            command.args(&prefix).arg("--version");
            command.stdout(Stdio::null()).stderr(Stdio::null());
            hide_window(&mut command);
            command
                .status()
                .ok()
                .filter(|status| status.success())
                .map(|_| Self {
                    program: program.to_owned(),
                    prefix,
                })
        })
    }
}

#[cfg(windows)]
fn hide_window(command: &mut Command) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    command.creation_flags(CREATE_NO_WINDOW);
}

#[cfg(not(windows))]
fn hide_window(_command: &mut Command) {}

/// What the kernel said.
#[derive(Debug, Clone, PartialEq)]
pub enum KernelEvent {
    /// The driver is up, with the Python version.
    Ready { version: String },
    /// Text printed while `cell` ran.
    Stream {
        cell: String,
        name: String,
        text: String,
    },
    /// The value of the last expression, as mime data.
    Result {
        cell: String,
        data: Value,
        count: i64,
    },
    /// The cell raised.
    Error {
        cell: String,
        ename: String,
        evalue: String,
        traceback: Vec<String>,
    },
    /// The cell finished (after its result or error), with the run count.
    Done { cell: String, count: i64 },
    /// Something the driver itself wrote on its standard error (a crash on start).
    Log(String),
    /// The process is gone.
    Exited,
}

/// One line of the driver's answer as an event.
#[must_use]
pub fn parse_event(line: &str) -> Option<KernelEvent> {
    let value: Value = serde_json::from_str(line.trim()).ok()?;
    let text = |key: &str| {
        value
            .get(key)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned()
    };
    let count = value.get("count").and_then(Value::as_i64).unwrap_or(0);
    match value.get("kind")?.as_str()? {
        "ready" => Some(KernelEvent::Ready {
            version: text("version"),
        }),
        "stream" => Some(KernelEvent::Stream {
            cell: text("cell"),
            name: text("name"),
            text: text("text"),
        }),
        "result" => Some(KernelEvent::Result {
            cell: text("cell"),
            data: value.get("data").cloned().unwrap_or_else(|| json!({})),
            count,
        }),
        "error" => Some(KernelEvent::Error {
            cell: text("cell"),
            ename: text("ename"),
            evalue: text("evalue"),
            traceback: value
                .get("traceback")
                .and_then(Value::as_array)
                .map(|lines| {
                    lines
                        .iter()
                        .filter_map(Value::as_str)
                        .map(str::to_owned)
                        .collect()
                })
                .unwrap_or_default(),
        }),
        "done" => Some(KernelEvent::Done {
            cell: text("cell"),
            count,
        }),
        _ => None,
    }
}

/// The cell `event` is about, `None` for the events that are not about one.
#[must_use]
pub fn event_cell(event: &KernelEvent) -> Option<&str> {
    match event {
        KernelEvent::Stream { cell, .. }
        | KernelEvent::Result { cell, .. }
        | KernelEvent::Error { cell, .. }
        | KernelEvent::Done { cell, .. } => Some(cell),
        _ => None,
    }
}

/// Puts what the kernel said into the outputs of `cell`, as nbformat has them: text of the same
/// stream joins the last output, a result is an `execute_result`, an error an `error`, and the
/// cell's run count is set when it is done. Returns whether the cell changed.
pub fn apply_event(cell: &mut NotebookCell, event: &KernelEvent) -> bool {
    match event {
        KernelEvent::Stream { name, text, .. } => {
            if let Some(last) = cell.outputs.last_mut()
                && last.get("output_type").and_then(Value::as_str) == Some("stream")
                && last.get("name").and_then(Value::as_str) == Some(name.as_str())
            {
                let joined = format!(
                    "{}{text}",
                    last.get("text").and_then(Value::as_str).unwrap_or_default()
                );
                last["text"] = Value::String(joined);
            } else {
                cell.outputs.push(json!({
                    "output_type": "stream",
                    "name": name,
                    "text": text,
                }));
            }
            true
        }
        KernelEvent::Result { data, count, .. } => {
            cell.outputs.push(json!({
                "output_type": "execute_result",
                "data": data,
                "metadata": {},
                "execution_count": count,
            }));
            true
        }
        KernelEvent::Error {
            ename,
            evalue,
            traceback,
            ..
        } => {
            cell.outputs.push(json!({
                "output_type": "error",
                "ename": ename,
                "evalue": evalue,
                "traceback": traceback,
            }));
            true
        }
        KernelEvent::Done { count, .. } => {
            cell.execution_count = Some(*count);
            true
        }
        _ => false,
    }
}

/// The running Python: its process and what it said, drained by [`Kernel::poll`].
pub struct Kernel {
    child: Child,
    stdin: Option<ChildStdin>,
    events: Receiver<KernelEvent>,
    ready: bool,
    exited: bool,
}

impl Kernel {
    /// Starts Python with the driver, in `cwd` (the notebook's folder) when given.
    ///
    /// # Errors
    /// The error of starting the process.
    pub fn start(python: &PythonCommand, cwd: Option<&Path>) -> io::Result<Self> {
        let mut command = Command::new(&python.program);
        command
            .args(&python.prefix)
            .args(["-u", "-c", DRIVER])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .env("PYTHONIOENCODING", "utf-8");
        if let Some(cwd) = cwd.filter(|cwd| cwd.is_dir()) {
            command.current_dir(cwd);
        }
        hide_window(&mut command);
        let mut child = command.spawn()?;
        let stdin = child.stdin.take();
        let (sender, events) = mpsc::channel();

        if let Some(stdout) = child.stdout.take() {
            let sender = sender.clone();
            thread::spawn(move || {
                for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                    if let Some(event) = parse_event(&line)
                        && sender.send(event).is_err()
                    {
                        return;
                    }
                }
                let _ = sender.send(KernelEvent::Exited);
            });
        }
        if let Some(stderr) = child.stderr.take() {
            thread::spawn(move || {
                for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                    if sender.send(KernelEvent::Log(line)).is_err() {
                        return;
                    }
                }
            });
        }
        Ok(Self {
            child,
            stdin,
            events,
            ready: false,
            exited: false,
        })
    }

    /// Sends `code` to run as `cell`. Cells run one after another in the order sent.
    ///
    /// # Errors
    /// The error of writing to the process, which is gone when this fails.
    pub fn execute(&mut self, cell: &str, code: &str) -> io::Result<()> {
        let Some(stdin) = self.stdin.as_mut() else {
            return Err(io::Error::new(
                io::ErrorKind::BrokenPipe,
                "the kernel is not running",
            ));
        };
        let request = json!({ "cell": cell, "code": code });
        writeln!(stdin, "{request}")?;
        stdin.flush()
    }

    /// What the kernel said since the last call. Never blocks.
    pub fn poll(&mut self) -> Vec<KernelEvent> {
        let mut events = Vec::new();
        while let Ok(event) = self.events.try_recv() {
            match &event {
                KernelEvent::Ready { .. } => self.ready = true,
                KernelEvent::Exited => self.exited = true,
                _ => {}
            }
            events.push(event);
        }
        events
    }

    /// Whether the driver said it is up.
    #[must_use]
    pub const fn is_ready(&self) -> bool {
        self.ready
    }

    /// Whether the process is gone (it said so, or it was stopped).
    #[must_use]
    pub const fn has_exited(&self) -> bool {
        self.exited
    }

    /// Stops the process. A running cell stops with it and the namespace is lost, which is what
    /// Interrupt and Restart Kernel do here: start again with [`Kernel::start`].
    pub fn stop(&mut self) {
        self.stdin = None;
        let _ = self.child.kill();
        let _ = self.child.wait();
        self.exited = true;
    }
}

impl Drop for Kernel {
    fn drop(&mut self) {
        self.stop();
    }
}

/// The order Run All, Run Above and Run Below send cells in, and where each run is.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RunQueue {
    waiting: std::collections::VecDeque<String>,
    running: Option<String>,
}

impl RunQueue {
    /// Queues the cells `ids`, in order.
    pub fn push_all(&mut self, ids: impl IntoIterator<Item = String>) {
        self.waiting.extend(ids);
    }

    /// The next cell to send, when none is running. It becomes the running one.
    pub fn next(&mut self) -> Option<String> {
        if self.running.is_some() {
            return None;
        }
        let next = self.waiting.pop_front()?;
        self.running = Some(next.clone());
        Some(next)
    }

    /// The cell `id` is done: it is no longer running. A failed cell stops the rest of a run, as
    /// in Jupyter's Run All.
    pub fn finished(&mut self, id: &str, failed: bool) {
        if self.running.as_deref() == Some(id) {
            self.running = None;
        }
        if failed {
            self.waiting.clear();
        }
    }

    /// Forgets everything (the kernel was stopped).
    pub fn clear(&mut self) {
        self.waiting.clear();
        self.running = None;
    }

    /// Whether a cell runs or waits.
    #[must_use]
    pub fn is_busy(&self) -> bool {
        self.running.is_some() || !self.waiting.is_empty()
    }

    /// The cell that runs now.
    #[must_use]
    pub fn running(&self) -> Option<&str> {
        self.running.as_deref()
    }

    /// How many cells wait behind the running one.
    #[must_use]
    pub fn waiting(&self) -> usize {
        self.waiting.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::notebooks::model::CellKind;

    #[test]
    fn events_parse_from_the_drivers_lines() {
        assert_eq!(
            parse_event(r#"{"kind":"stream","cell":"c1","name":"stdout","text":"hi\n"}"#),
            Some(KernelEvent::Stream {
                cell: "c1".into(),
                name: "stdout".into(),
                text: "hi\n".into()
            })
        );
        assert_eq!(
            parse_event(r#"{"kind":"done","cell":"c1","count":4}"#),
            Some(KernelEvent::Done {
                cell: "c1".into(),
                count: 4
            })
        );
        let error = parse_event(
            r#"{"kind":"error","cell":"c","ename":"ValueError","evalue":"x","traceback":["a","b"]}"#,
        );
        assert!(
            matches!(error, Some(KernelEvent::Error { traceback, .. }) if traceback == ["a", "b"])
        );
        assert_eq!(parse_event("not json"), None);
        assert_eq!(parse_event(r#"{"kind":"other"}"#), None);
    }

    #[test]
    fn outputs_are_what_nbformat_has() {
        let mut cell = NotebookCell::new(CellKind::Code);
        let stream = |name: &str, text: &str| KernelEvent::Stream {
            cell: "c".into(),
            name: name.into(),
            text: text.into(),
        };
        apply_event(&mut cell, &stream("stdout", "a"));
        apply_event(&mut cell, &stream("stdout", "b\n"));
        apply_event(&mut cell, &stream("stderr", "warn\n"));
        apply_event(&mut cell, &stream("stdout", "c\n"));
        apply_event(
            &mut cell,
            &KernelEvent::Result {
                cell: "c".into(),
                data: json!({"text/plain": "3"}),
                count: 1,
            },
        );
        assert!(apply_event(
            &mut cell,
            &KernelEvent::Done {
                cell: "c".into(),
                count: 1
            }
        ));
        assert_eq!(cell.execution_count, Some(1));
        assert_eq!(cell.outputs.len(), 4);
        assert_eq!(cell.outputs[0]["text"], "ab\n");
        assert_eq!(cell.outputs[1]["name"], "stderr");
        assert_eq!(cell.outputs[3]["output_type"], "execute_result");
        assert!(!apply_event(&mut cell, &KernelEvent::Exited));
    }

    #[test]
    fn a_failed_cell_stops_the_rest_of_a_run() {
        let mut queue = RunQueue::default();
        queue.push_all(["a".to_owned(), "b".to_owned(), "c".to_owned()]);
        assert_eq!(queue.next().as_deref(), Some("a"));
        assert_eq!(queue.next(), None, "one at a time");
        assert_eq!(queue.waiting(), 2);
        queue.finished("a", false);
        assert_eq!(queue.next().as_deref(), Some("b"));
        queue.finished("b", true);
        assert!(!queue.is_busy());
        assert_eq!(queue.next(), None);
    }

    /// Runs real Python when the machine has it; says nothing when it does not.
    #[test]
    fn python_runs_cells_and_keeps_its_namespace() {
        let Some(python) = PythonCommand::discover() else {
            return;
        };
        let Ok(mut kernel) = Kernel::start(&python, None) else {
            return;
        };
        kernel
            .execute("one", "x = 41\nprint('hello')")
            .expect("sent");
        kernel.execute("two", "x + 1").expect("sent");
        kernel.execute("three", "1/0").expect("sent");

        let mut seen = Vec::new();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
        let mut dones = 0;
        while dones < 3 && std::time::Instant::now() < deadline {
            for event in kernel.poll() {
                if matches!(event, KernelEvent::Done { .. }) {
                    dones += 1;
                }
                seen.push(event);
            }
            thread::sleep(std::time::Duration::from_millis(20));
        }
        assert_eq!(dones, 3, "{seen:?}");
        assert!(seen.iter().any(|e| matches!(e,
            KernelEvent::Stream { cell, text, .. } if cell == "one" && text.starts_with("hello"))));
        assert!(
            seen.iter().any(|e| matches!(e,
            KernelEvent::Result { cell, data, .. } if cell == "two" && data["text/plain"] == "42"))
        );
        assert!(seen.iter().any(|e| matches!(e,
            KernelEvent::Error { cell, ename, .. } if cell == "three" && ename == "ZeroDivisionError")));
        kernel.stop();
        assert!(kernel.has_exited());
    }
}
