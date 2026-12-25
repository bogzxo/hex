//! Runs an extension that is a project of HIDL: the functions of `hex.…` that Hex gives it, and what it waits for.
//!
//! No function here calls the script. What one sets off for others, as an edit or a menu, is an [`Ask`] that
//! `app/extensions.rs` takes when the script has returned. Only the text of the file on screen changes at once, in the
//! copy that the extensions share, so that a script reads what it has just written.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use hidl_compiler::mir::FnId;
use hidl_runtime::bindings::{Error, Result as Given};
use hidl_runtime::vm::Limits;
use hidl_runtime::{Coroutine, CoroutineData, Handle, Heap, Trap, Value as V, Vm};
use hidl_syntax::data;
use horizon_hidl::Value;

use super::own_files::OwnFiles;
use super::manifest::{ExtensionCommandInfo, ExtensionManifest, ExtensionSetting, ExtensionSettingKind};
use super::project::{Built, ProjectCommand, place};
use super::runtime::{
    EditorContextSnapshot, ExtensionTextPos, canonical_lenient, file_stamp, find_up, path_within, same_file,
};
use super::time_limit::TimeLimit;
use crate::bridge::{DiagnosticItem, Severity};

/// How long one function may take, and how long it may for Tab, where somebody waits for the key.
const MOST_TIME: Duration = Duration::from_secs(1);
const MOST_TIME_OF_TAB: Duration = Duration::from_millis(50);
/// `main` makes tables and reads files.
const MOST_TIME_OF_MAIN: Duration = Duration::from_secs(2);

const SHORTEST_TIMER: Duration = Duration::from_millis(100);
/// How often watched files are looked at, and for how long one is left alone before it counts as changed.
const LOOK_EVERY: Duration = Duration::from_millis(500);
const LEFT_ALONE: Duration = Duration::from_millis(250);
/// A function that fails this often without once going well isn't called any more.
const MOST_FAILURES: u32 = 5;
/// The most asks of one function, so that a loop can't fill the memory.
const MOST_ASKS: usize = 10_000;
/// The folders beside Hex's own files that hold what the user writes.
const OF_THE_USER: [&str; 3] = ["scratchpads", "notes", "first_programs"];

/// The file on screen as the extensions know it. All of them share one copy.
#[derive(Debug, Clone, Default)]
pub struct Screen {
    pub snapshot: EditorContextSnapshot,
    /// One step of indentation in it.
    pub indent: String,
    /// An extension has written into the copy, so it can't be brought up to date line by line.
    pub is_written: bool,
}

pub type SharedScreen = Rc<RefCell<Screen>>;

/// What a function wants from Hex, in the order in which it said so.
#[derive(Debug, Clone, PartialEq)]
pub enum Ask {
    Replace { file: Option<PathBuf>, from: ExtensionTextPos, to: ExtensionTextPos, written: String, caret: Option<usize> },
    Select { file: Option<PathBuf>, from: ExtensionTextPos, to: ExtensionTextPos },
    Open(PathBuf),
    SetSetting { name: String, value: Value },
    TitleNote(String),
    Say { message: String, is_wrong: bool },
    Problems { file: PathBuf, found: Vec<DiagnosticItem> },
    Copy(String),
    Menu { waits: Waits, choices: Vec<(String, String)> },
    Prompt { waits: Waits, title: String, message: String, value: String, button: String },
}

/// What a menu or a question gives its answer to.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Waits(Handle<Coroutine>);

/// What the user said to a menu or a question. `None` is Escape.
#[derive(Debug, Clone, PartialEq)]
pub enum Answer {
    Picked(Option<usize>),
    Typed(Option<String>),
}

/// What an extension listens for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    Open,
    Save,
    Change,
    Tab,
    Setting,
    File,
}

impl Event {
    fn of(name: &str) -> Option<Self> {
        Some(match name {
            "open" => Self::Open,
            "save" => Self::Save,
            "change" => Self::Change,
            "tab" => Self::Tab,
            "setting" => Self::Setting,
            "file" => Self::File,
            _ => return None,
        })
    }
}

struct Listener {
    event: Event,
    number: i64,
    failures: u32,
    /// Of `Event::File`.
    watched: Option<Watched>,
}

struct Watched {
    path: PathBuf,
    stamp: Option<(SystemTime, u64)>,
    changed: Option<Instant>,
}

struct Timer {
    number: i64,
    every: Duration,
    due: Instant,
    repeats: bool,
    failures: u32,
}

/// What the functions of `hex.…` reach.
struct Host {
    folder: PathBuf,
    /// All that it can read in its own folder.
    own: Arc<OwnFiles>,
    kept: Option<PathBuf>,
    settings: Vec<(ExtensionSetting, Value)>,
    screen: SharedScreen,
    listeners: Vec<Listener>,
    timers: Vec<Timer>,
    asks: Vec<Ask>,
    looked: Instant,
}

/// How a function ended.
#[derive(Debug, Clone, PartialEq)]
pub enum Ended {
    Done(bool),
    /// It waits for an answer or for a time.
    Waits,
    Failed(String),
}

pub struct Machine {
    vm: Vm,
    host: Rc<RefCell<Host>>,
    call: FnId,
    commands: Vec<ProjectCommand>,
    waiting: Vec<Handle<Coroutine>>,
    /// Until when the times of the script have moved on.
    clock: Instant,
}

impl Machine {
    /// Puts the program into a machine and runs its `main`. Says what failed there, the rest of it runs all the same.
    pub fn start(
        built: Built,
        manifest: &ExtensionManifest,
        own: Arc<OwnFiles>,
        values: &HashMap<String, Value>,
        kept: Option<PathBuf>,
        screen: SharedScreen,
        limit: &mut TimeLimit,
    ) -> Result<(Self, Option<String>), String> {
        // The time counts and not the steps, which say little about how long something takes.
        let limits = Limits { steps: u64::MAX, ..Limits::default() };
        let mut vm = Vm::from_shared_arc(built.program, limits).map_err(|error| error.to_string())?;
        let told = |error: Error| format!("its library isn't there: {error:?}");
        hidl_std::install(&mut vm, hidl_std::Capabilities::sandboxed()).map_err(told)?;
        vm.bindings_mut().install_math().map_err(told)?;
        let seed = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |since| since.as_nanos() as i64);
        vm.heap_mut().seed_random(seed);
        let settings = manifest.settings.iter().map(|setting| {
            let value = values.get(&setting.key).and_then(|value| setting.fitted(value));
            (setting.clone(), value.unwrap_or_else(|| setting.default.clone()))
        });
        let host = Rc::new(RefCell::new(Host {
            folder: manifest.folder.clone(),
            own,
            kept,
            settings: settings.collect(),
            screen,
            listeners: Vec::new(),
            timers: Vec::new(),
            asks: Vec::new(),
            looked: Instant::now(),
        }));
        install(&mut vm, &host).map_err(told)?;
        let mut it = Self { vm, host, call: built.call, commands: built.commands, waiting: Vec::new(), clock: Instant::now() };
        let main = built.main;
        let ended = it.enter(limit, MOST_TIME_OF_MAIN, |vm| match main {
            Some(main) => vm.call(main, &[]),
            None => vm.initialize(),
        });
        let wrong = if let Ended::Failed(why) = ended { Some(why) } else { None };
        Ok((it, wrong))
    }

    pub fn command_infos(&self, id: &str, name: &str) -> Vec<ExtensionCommandInfo> {
        let info = |command: &ProjectCommand| ExtensionCommandInfo {
            id: format!("ext:{id}:{}", command.title),
            title: command.title.clone(),
            extension_id: id.to_owned(),
            extension_name: name.to_owned(),
            name: command.title.clone(),
            shortcut: command.shortcut.clone(),
        };
        self.commands.iter().map(info).collect()
    }

    /// `None` if there is no command of this name.
    pub fn run_command(&mut self, limit: &mut TimeLimit, title: &str) -> Option<Ended> {
        let function = self.commands.iter().find(|command| command.title == title)?.function;
        Some(self.enter(limit, MOST_TIME, |vm| vm.call(function, &[])))
    }

    pub fn listens_to(&self, event: Event) -> bool {
        self.host.borrow().listeners.iter().any(|it| it.event == event)
    }

    /// Calls every function that listens for `event`. One that fails keeps no other from its turn. Gives what failed.
    pub fn raise(&mut self, limit: &mut TimeLimit, event: Event, what: &str) -> Vec<String> {
        let numbers = self.numbers(event);
        numbers.into_iter().filter_map(|number| self.call(limit, MOST_TIME, number, what).1).collect()
    }

    /// Whether one of its functions took the Tab key, and what failed.
    pub fn take_tab(&mut self, limit: &mut TimeLimit) -> (bool, Vec<String>) {
        let mut failed = Vec::new();
        for number in self.numbers(Event::Tab) {
            let (took, wrong) = self.call(limit, MOST_TIME_OF_TAB, number, "");
            failed.extend(wrong);
            if took {
                return (true, failed);
            }
        }
        (false, failed)
    }

    fn numbers(&self, event: Event) -> Vec<i64> {
        let host = self.host.borrow();
        host.listeners.iter().filter(|it| it.event == event).map(|it| it.number).collect()
    }

    /// Whether the function with this number said yes or waits, and why it failed.
    fn call(&mut self, limit: &mut TimeLimit, most: Duration, number: i64, what: &str) -> (bool, Option<String>) {
        let entry = self.call;
        let ended = self.enter(limit, most, |vm| vm.call(entry, &[V::Int(number), V::Text(what.into())]));
        let (said, wrong) = match ended {
            Ended::Done(said) => (said, None),
            Ended::Waits => (true, None),
            Ended::Failed(why) => (false, Some(why)),
        };
        let mut host = self.host.borrow_mut();
        let Host { listeners, timers, .. } = &mut *host;
        let listener = listeners.iter_mut().find(|it| it.number == number).map(|it| &mut it.failures);
        let timer = timers.iter_mut().find(|it| it.number == number).map(|it| &mut it.failures);
        let Some(failures) = listener.or(timer) else {
            return (said, wrong);
        };
        *failures = if wrong.is_some() { *failures + 1 } else { 0 };
        if *failures < MOST_FAILURES {
            return (said, wrong);
        }
        listeners.retain(|it| it.number != number);
        timers.retain(|it| it.number != number);
        (said, wrong.map(|why| format!("{why}. It failed {MOST_FAILURES} times in a row and is left alone until the extension starts again")))
    }

    fn enter(
        &mut self,
        limit: &mut TimeLimit,
        most: Duration,
        run: impl FnOnce(&mut Vm) -> Result<V, Trap>,
    ) -> Ended {
        self.move_on();
        let stop = self.vm.cancellation();
        let vm = &mut self.vm;
        let result = limit.within(most, &stop, || run(vm));
        let ended = self.ended(result, most);
        // What the function has left behind is cleared away now, nothing runs between two of them.
        let _ = self.vm.finish_tick();
        ended
    }

    fn ended(&mut self, result: Result<V, Trap>, most: Duration) -> Ended {
        if let Some(fault) = self.vm.fault() {
            let file = self.vm.program().mir().files.get(hidl_compiler::mir::Source(fault.site.file as u32));
            let file = file.map_or(String::new(), |file| format!("{}, line {}, ", file.path, fault.line));
            let why = match &fault.reason {
                hidl_runtime::vm::Reason::Cancelled => {
                    format!("it took longer than {} and was stopped", spoken(most))
                }
                hidl_runtime::vm::Reason::Host { error: Error::Failed(why), .. } => why.clone(),
                reason => reason.to_string(),
            };
            self.vm.forget_fault();
            return Ended::Failed(format!("{file}{why}"));
        }
        match result {
            Ok(value) => Ended::Done(value == V::Bool(true)),
            Err(Trap::Suspended(waits)) => {
                self.waiting.push(waits);
                Ended::Waits
            }
            Err(trap) => {
                self.vm.forget_fault();
                Ended::Failed(trap.to_string())
            }
        }
    }

    /// Lets the times of the script go on, for an `await 200ms` in it.
    fn move_on(&mut self) {
        let passed = self.clock.elapsed();
        self.clock += passed;
        let frames = (passed.as_secs_f64() * 60.0).round() as u64;
        // Only a machine that stands in the middle of something refuses, and this one never does between two calls.
        let _ = self.vm.advance_timers(frames, passed);
    }

    /// Gives a menu or a question its answer. Nothing happens if the script doesn't wait for it any more.
    pub fn answer(&mut self, limit: &mut TimeLimit, waits: Waits, answer: Answer) -> Option<String> {
        let at = self.waiting.iter().position(|&it| self.vm.waiting_on(it) == Some(waits.0))?;
        let waiting = self.waiting.swap_remove(at);
        let value = match answer {
            Answer::Picked(picked) => picked.map_or(V::Null, |at| V::Int(at as i64)),
            Answer::Typed(typed) => typed.map_or(V::Null, |text| V::Text(text.into())),
        };
        match self.enter(limit, MOST_TIME, |vm| vm.resume(waiting, value)) {
            Ended::Failed(why) => Some(why),
            Ended::Done(_) | Ended::Waits => None,
        }
    }

    /// When this wants to be [`run_due`](Self::run_due) again. `None` if nothing in it waits for a time.
    pub fn next_due(&self) -> Option<Instant> {
        let host = self.host.borrow();
        let timers = host.timers.iter().map(|timer| timer.due);
        // A file that changed is told when it was left alone. That one changes at all wakes no window that rests, it is
        // seen with the next picture.
        let changes = host.listeners.iter().any(|it| it.watched.as_ref().is_some_and(|it| it.changed.is_some()));
        let files = changes.then(|| host.looked + LOOK_EVERY);
        let waits = self.waiting.iter().filter_map(|&it| {
            let after = match self.vm.timer_delay(it).ok()?? {
                hidl_runtime::vm::TimerDelay::Frames(frames) => Duration::from_secs_f64(frames as f64 / 60.0),
                hidl_runtime::vm::TimerDelay::Time(time) => time,
            };
            Some(self.clock + after)
        });
        timers.chain(files).chain(waits).min()
    }

    /// Whether [`run_due`](Self::run_due) has something to do.
    pub fn is_due(&self, now: Instant) -> bool {
        let host = self.host.borrow();
        let looks = host.listeners.iter().any(|it| it.watched.is_some()) && host.looked + LOOK_EVERY <= now;
        looks || self.next_due().is_some_and(|due| due <= now)
    }

    /// Runs what is due: timers, what waits for a time, and who watches a file that changed. Gives what failed.
    pub fn run_due(&mut self, limit: &mut TimeLimit) -> Vec<String> {
        let mut failed = Vec::new();
        let now = Instant::now();
        let mut due = Vec::new();
        self.host.borrow_mut().timers.retain_mut(|timer| {
            if timer.due > now {
                return true;
            }
            due.push(timer.number);
            timer.due = now + timer.every;
            timer.repeats
        });
        for number in due {
            failed.extend(self.call(limit, MOST_TIME, number, "").1);
        }

        self.move_on();
        let ready: Vec<_> = self.vm.ready_timers().filter(|it| self.waiting.contains(it)).collect();
        for waiting in ready {
            self.waiting.retain(|it| *it != waiting);
            if let Ended::Failed(why) = self.enter(limit, MOST_TIME, |vm| vm.resume(waiting, V::Null)) {
                failed.push(why);
            }
        }

        for (number, path) in self.changed_files(now) {
            failed.extend(self.call(limit, MOST_TIME, number, &path).1);
        }
        failed
    }

    fn changed_files(&self, now: Instant) -> Vec<(i64, String)> {
        let mut host = self.host.borrow_mut();
        if now < host.looked + LOOK_EVERY {
            return Vec::new();
        }
        host.looked = now;
        let mut changed = Vec::new();
        for listener in &mut host.listeners {
            let Some(watched) = &mut listener.watched else { continue };
            let stamp = file_stamp(&watched.path);
            if stamp != watched.stamp {
                watched.stamp = stamp;
                watched.changed = Some(now);
            }
            if watched.changed.take_if(|at| now.duration_since(*at) >= LEFT_ALONE).is_some() {
                changed.push((listener.number, watched.path.to_string_lossy().into_owned()));
            }
        }
        changed
    }

    pub fn take_asks(&mut self) -> Vec<Ask> {
        std::mem::take(&mut self.host.borrow_mut().asks)
    }

    /// Another value for a setting. Whether it is one, so that who listens is only told of a change.
    pub fn set_setting(&mut self, name: &str, value: &Value) -> bool {
        self.host.borrow_mut().set_setting(name, value).unwrap_or(false)
    }
}

fn spoken(time: Duration) -> String {
    match time.as_millis() {
        1000 => "a second".to_owned(),
        millis if millis < 1000 => format!("{millis} ms"),
        millis => format!("{} seconds", millis / 1000),
    }
}

impl Host {
    fn ask(&mut self, ask: Ask) -> Given<V> {
        if self.asks.len() >= MOST_ASKS {
            return Err(Error::Failed("it asks Hex for too much at once".to_owned()));
        }
        self.asks.push(ask);
        Ok(V::Null)
    }

    /// The path of a file it may reach: in its own folder, in the one for what it keeps, in the folders that are open,
    /// the file on screen, and one that the user picked in its settings.
    fn reach(&self, raw: &str) -> Given<PathBuf> {
        let screen = self.screen.borrow();
        let mut roots = screen.snapshot.roots.clone();
        roots.extend(self.kept.clone());
        let picked = self.settings.iter().filter(|(setting, _)| setting.kind == ExtensionSettingKind::Path);
        // The usual value was picked by whoever wrote the extension and not by the user.
        let picked = picked.filter(|(setting, value)| *value != setting.default);
        let picked = picked.filter_map(|(_, value)| value.as_str()).filter(|path| !path.trim().is_empty());
        roots.extend(picked.map(PathBuf::from).filter(|path| path.is_absolute()));
        let path = path_within(&self.folder, &roots, screen.snapshot.file_path.as_deref(), raw).map_err(Error::Failed)?;
        if self.is_of_hex(&path) {
            return Err(Error::Failed(format!("{raw} belongs to Hex itself")));
        }
        Ok(path)
    }

    /// Whether it is one of the files in which Hex keeps what it knows, such as which extensions are trusted, or
    /// belongs to another extension. That holds too when somebody has opened Hex's own folder.
    fn is_of_hex(&self, path: &Path) -> bool {
        let Some(data) = self.kept.as_deref().and_then(|kept| kept.parent()?.parent()) else { return false };
        let path = canonical_lenient(path);
        let Ok(within) = path.strip_prefix(canonical_lenient(data)) else { return false };
        let is_in = |folder: &Path| path.starts_with(canonical_lenient(folder));
        let is_text_of_the_user = OF_THE_USER.iter().any(|folder| within.starts_with(folder));
        !(is_text_of_the_user || is_in(&self.folder) || self.kept.as_deref().is_some_and(is_in))
    }

    /// The path in its own folder, with `/` in it.
    fn in_own_folder(&self, path: &Path) -> Option<String> {
        let (path, folder) = (canonical_lenient(path), canonical_lenient(&self.folder));
        Some(path.strip_prefix(folder).ok()?.to_str()?.replace('\\', "/"))
    }

    fn is_on_screen(&self, path: &Path) -> bool {
        self.screen.borrow().snapshot.file_path.as_deref().is_some_and(|own| same_file(own, path))
    }

    fn read(&self, raw: &str) -> Given<Option<String>> {
        let path = self.reach(raw)?;
        if self.is_on_screen(&path) {
            return Ok(Some(self.screen.borrow().snapshot.lines.join("\n")));
        }
        // Its own files are read once, together with its program, and are what was trusted.
        if let Some(own) = self.in_own_folder(&path) {
            return Ok(self.own.text(&own).map(str::to_owned));
        }
        Ok(std::fs::read_to_string(path).ok())
    }

    fn write(&mut self, raw: &str, content: &str) -> Given<V> {
        let path = self.reach(raw)?;
        if self.is_on_screen(&path) {
            let from = ExtensionTextPos { line: 1, column: 1 };
            let to = self.screen.borrow().end();
            return self.replace(from, to, content, Some(0));
        }
        if self.in_own_folder(&path).is_some() {
            let kept = "an extension can't change its own folder. What it keeps goes into hex.kept_folder()";
            return Err(Error::Failed(kept.to_owned()));
        }
        let written = path.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| std::fs::write(&path, content));
        written.map(|()| V::Null).map_err(|error| Error::Failed(format!("{raw} can't be written: {error}")))
    }

    fn replace(&mut self, from: ExtensionTextPos, to: ExtensionTextPos, written: &str, caret: Option<usize>) -> Given<V> {
        let written = written.replace("\r\n", "\n").replace('\r', "\n");
        let on_screen = self.screen.borrow().snapshot.file_path.clone();
        if on_screen.is_some_and(|path| self.is_of_hex(&path) || self.in_own_folder(&path).is_some()) {
            return Err(Error::Failed("the file on screen is one that no extension may change".to_owned()));
        }
        let file = {
            let mut screen = self.screen.borrow_mut();
            if screen.snapshot.caret.is_none() {
                return Err(Error::Failed("there is no file on screen".to_owned()));
            }
            screen.replace(from, to, &written, caret);
            screen.snapshot.file_path.clone()
        };
        self.ask(Ask::Replace { file, from, to, written, caret })
    }

    fn select(&mut self, from: ExtensionTextPos, to: ExtensionTextPos) -> Given<V> {
        let file = {
            let mut screen = self.screen.borrow_mut();
            if screen.snapshot.caret.is_none() {
                return Err(Error::Failed("there is no file on screen".to_owned()));
            }
            screen.select(from, to);
            screen.snapshot.file_path.clone()
        };
        self.ask(Ask::Select { file, from, to })
    }

    fn setting(&self, name: &str) -> Option<&Value> {
        self.settings.iter().find(|(setting, _)| setting.key == name).map(|(_, value)| value)
    }

    /// Whether the value is another one than before. `None` if it fits no setting.
    fn set_setting(&mut self, name: &str, value: &Value) -> Option<bool> {
        let (setting, now) = self.settings.iter_mut().find(|(setting, _)| setting.key == name)?;
        let value = setting.fitted(value)?;
        let is_new = *now != value;
        *now = value;
        Some(is_new)
    }
}

impl Screen {
    fn end(&self) -> ExtensionTextPos {
        let lines = &self.snapshot.lines;
        let last = lines.last().map_or(0, |line| line.chars().count());
        ExtensionTextPos { line: lines.len().max(1), column: last + 1 }
    }

    /// The place in the lines, brought into the text: the line from 0 and the byte in it.
    fn at(&self, place: ExtensionTextPos) -> (usize, usize) {
        let lines = &self.snapshot.lines;
        let Some(line) = lines.get(place.line.saturating_sub(1)) else {
            return (lines.len().saturating_sub(1), lines.last().map_or(0, String::len));
        };
        let byte = line.char_indices().nth(place.column.saturating_sub(1)).map_or(line.len(), |(at, _)| at);
        (place.line.saturating_sub(1), byte)
    }

    fn place_of(&self, (line, byte): (usize, usize)) -> ExtensionTextPos {
        let column = self.snapshot.lines.get(line).map_or(0, |text| text[..byte].chars().count());
        ExtensionTextPos { line: line + 1, column: column + 1 }
    }

    fn replace(&mut self, from: ExtensionTextPos, to: ExtensionTextPos, written: &str, caret: Option<usize>) {
        let (from, to) = (self.at(from), self.at(to));
        let (from, to) = (from.min(to), from.max(to));
        let lines = Arc::make_mut(&mut self.snapshot.lines);
        if lines.is_empty() {
            lines.push(String::new());
        }
        let text = format!("{}{written}{}", &lines[from.0][..from.1], &lines[to.0][to.1..]);
        lines.splice(from.0..=to.0, text.split('\n').map(str::to_owned));
        let before: String = written.chars().take(caret.unwrap_or(usize::MAX)).collect();
        let line = from.0 + before.matches('\n').count();
        let byte = before.rfind('\n').map_or(from.1 + before.len(), |end| before.len() - end - 1);
        let caret = self.place_of((line, byte));
        self.is_written = true;
        self.choose(caret, caret);
    }

    fn select(&mut self, from: ExtensionTextPos, to: ExtensionTextPos) {
        let (from, to) = (self.place_of(self.at(from)), self.place_of(self.at(to)));
        self.choose(from, to);
    }

    fn choose(&mut self, from: ExtensionTextPos, to: ExtensionTextPos) {
        let (start, end) = (self.at(from).min(self.at(to)), self.at(from).max(self.at(to)));
        let (first, last) = (self.place_of(start), self.place_of(end));
        let lines = &self.snapshot.lines;
        let mut text = String::new();
        for line in start.0..=end.0 {
            let own = lines.get(line).map_or("", String::as_str);
            let begin = if line == start.0 { start.1 } else { 0 };
            let stop = if line == end.0 { end.1 } else { own.len() };
            if line > start.0 {
                text.push('\n');
            }
            text.push_str(&own[begin..stop]);
        }
        let snapshot = &mut self.snapshot;
        snapshot.selection_text = text;
        let is_some = first != last;
        snapshot.selection_from = is_some.then_some(first);
        snapshot.selection_to = is_some.then_some(last);
        snapshot.caret = Some(to);
    }
}

fn text(value: &V) -> Given<String> {
    match value {
        V::Text(text) => Ok(text.to_string()),
        _ => Err(Error::WrongKind),
    }
}

fn whole(value: &V) -> Given<usize> {
    match value {
        V::Int(number) => Ok(usize::try_from(*number).unwrap_or(0)),
        _ => Err(Error::WrongKind),
    }
}

fn maybe<T>(value: &V, read: impl FnOnce(&V) -> Given<T>) -> Given<Option<T>> {
    if *value == V::Null { Ok(None) } else { read(value).map(Some) }
}

fn time(value: &V) -> Given<Duration> {
    let seconds = match value {
        V::Seconds(time) => *time,
        V::Milliseconds(time) => time / 1000.0,
        _ => return Err(Error::WrongKind),
    };
    Duration::try_from_secs_f64(seconds).map_err(|_| Error::Failed("that is no time to wait for".to_owned()))
}

fn field<'h>(heap: &'h Heap, value: &V, name: &'static str) -> Given<&'h V> {
    let fields = match value {
        V::Object(object) => heap.object(*object)?,
        V::Map(map) => heap.map(*map)?,
        _ => return Err(Error::WrongKind),
    };
    fields.get(name).ok_or(Error::Missing(name))
}

fn position(heap: &Heap, value: &V) -> Given<ExtensionTextPos> {
    let of = |name| field(heap, value, name).and_then(whole).map(|number| number.max(1));
    Ok(ExtensionTextPos { line: of("line")?, column: of("column")? })
}

fn texts(heap: &Heap, value: &V) -> Given<Vec<String>> {
    match value {
        V::List(list) => heap.list(*list)?.iter().map(text).collect(),
        _ => Err(Error::WrongKind),
    }
}

fn object(heap: &mut Heap, fields: impl IntoIterator<Item = (&'static str, V)>) -> Given<V> {
    let object = heap.alloc_object()?;
    for (name, value) in fields {
        heap.set_field(object, name, value)?;
    }
    Ok(V::Object(object))
}

fn placed(heap: &mut Heap, at: ExtensionTextPos) -> Given<V> {
    object(heap, [("line", V::Int(at.line as i64)), ("column", V::Int(at.column as i64))])
}

/// Something for the script to wait for until [`Machine::answer`].
fn waits(heap: &mut Heap) -> Given<(Waits, V)> {
    let token = CoroutineData { function: u32::MAX, version: 0, pc: 0, stack: Vec::new() };
    let token = heap.alloc_coroutine(token)?;
    Ok((Waits(token), V::Coroutine(token)))
}

/// A setting as the script reads it.
fn given(setting: &ExtensionSetting, value: &Value) -> V {
    match value {
        Value::Bool(on) => V::Bool(*on),
        Value::Number(number) if setting.is_whole => V::Int(number.round() as i64),
        Value::Number(number) => V::F64(*number),
        Value::String(text) => V::Text(text.as_str().into()),
        _ => V::Null,
    }
}

fn kept(value: &V) -> Given<Value> {
    Ok(match value {
        V::Bool(on) => Value::Bool(*on),
        V::Int(number) => Value::Number(*number as f64),
        V::F32(number) => Value::Number(f64::from(*number)),
        V::F64(number) => Value::Number(*number),
        V::Text(text) => Value::String(text.to_string()),
        _ => return Err(Error::Failed("a setting is a text, a number or true and false".to_owned())),
    })
}

/// A value of a file with data.
fn read_data(heap: &mut Heap, value: &data::Value<'_>) -> Given<V> {
    Ok(match value {
        data::Value::Null => V::Null,
        data::Value::Bool(on) => V::Bool(*on),
        data::Value::Number(number) => {
            let read = number.value();
            match number.unit {
                "" if !number.digits.contains(['.', 'e', 'E']) || number.digits.starts_with("0x") => V::Int(read as i64),
                "" => V::F64(read),
                "ms" => V::Milliseconds(read),
                "s" => V::Seconds(read),
                "deg" => V::Degrees(read),
                "%" => V::Percent(read),
                "px" => V::Px(read),
                unit => return Err(Error::Failed(format!("an extension can't read a number with '{unit}'"))),
            }
        }
        data::Value::Text(text) => V::Text(text.as_str().into()),
        data::Value::Name(name) => V::Text((*name).into()),
        data::Value::Vector(items) | data::Value::List(items) => {
            let items = items.iter().map(|item| read_data(heap, &item.value)).collect::<Given<Vec<_>>>()?;
            V::List(heap.list_from(items)?)
        }
        data::Value::Block(entries) => read_block(heap, entries)?,
    })
}

fn read_block(heap: &mut Heap, entries: &[data::Entry<'_>]) -> Given<V> {
    let map = heap.alloc_map()?;
    for entry in entries {
        let value = read_data(heap, &entry.item.value)?;
        heap.map_insert(map, &entry.key, value)?;
    }
    Ok(V::Map(map))
}

type Params = &'static [(&'static str, &'static str)];

/// The functions that `hex.hor` of the compiler calls. Their names stand in `extension::HOST_NAMES`.
fn install(vm: &mut Vm, host: &Rc<RefCell<Host>>) -> Given<()> {
    let mut give = |name: &'static str, params: Params, call: fn(&mut Host, &mut Heap, &[V]) -> Given<V>| {
        let host = host.clone();
        vm.bindings_mut().install_effect(name, params, "dynamic", move |heap, given| {
            if given.len() != params.len() {
                return Err(Error::Arity { expected: params.len(), actual: given.len() });
            }
            call(&mut host.borrow_mut(), heap, given)
        })
    };

    give("__hex_version", &[], |_, _, _| Ok(V::Text(env!("CARGO_PKG_VERSION").into())))?;
    give("__hex_folder", &[], |host, _, _| Ok(V::Text(spoken_path(&host.folder).into())))?;
    give("__hex_kept_folder", &[], |host, _, _| {
        let folder = host.kept.as_ref().ok_or_else(|| Error::Failed("Hex has no folder to keep files in".to_owned()))?;
        std::fs::create_dir_all(folder).map_err(|error| Error::Failed(format!("{}: {error}", folder.display())))?;
        Ok(V::Text(spoken_path(folder).into()))
    })?;
    give("__hex_title_note", &[("message", "text")], |host, _, given| {
        let note = text(&given[0])?.replace(['\r', '\n'], " ");
        host.ask(Ask::TitleNote(note))
    })?;
    give("__hex_say", &[("message", "text"), ("is_wrong", "bool")], |host, _, given| {
        let message = text(&given[0])?;
        host.ask(Ask::Say { message, is_wrong: given[1] == V::Bool(true) })
    })?;

    give("__hex_setting", &[("name", "text")], |host, _, given_to| {
        let name = text(&given_to[0])?;
        let found = host.settings.iter().find(|(setting, _)| setting.key == name);
        let (setting, value) = found.ok_or_else(|| Error::Failed(format!("there is no setting '{name}'")))?;
        Ok(given(setting, value))
    })?;
    give("__hex_set_setting", &[("name", "text"), ("value", "dynamic")], |host, _, given| {
        let (name, value) = (text(&given[0])?, kept(&given[1])?);
        // A path lets the extension reach a file, so only the user picks one.
        let is_path = |of: &(ExtensionSetting, Value)| of.0.key == name && of.0.kind == ExtensionSettingKind::Path;
        if host.settings.iter().any(|of| is_path(of) && of.0.default != value && of.1 != value) {
            return Err(Error::Failed(format!("only the user can pick the path in '{name}'")));
        }
        // The script reads the new value from now on. Who listens hears of it when this function is done.
        match host.set_setting(&name, &value) {
            Some(false) => Ok(V::Null),
            Some(true) => {
                let value = host.setting(&name).cloned().unwrap_or(value);
                host.ask(Ask::SetSetting { name, value })
            }
            None => Err(Error::Failed(format!("the setting '{name}' isn't there or can't have this value"))),
        }
    })?;

    give("__hex_file", &[], |host, _, _| {
        let screen = host.screen.borrow();
        Ok(screen.snapshot.file_path.as_deref().map_or(V::Null, |path| V::Text(spoken_path(path).into())))
    })?;
    give("__hex_lines", &[("first", "int"), ("last", "int?")], |host, heap, given| {
        let screen = host.screen.borrow();
        if screen.snapshot.caret.is_none() {
            return Ok(V::Null);
        }
        let lines = &screen.snapshot.lines;
        let first = whole(&given[0])?.saturating_sub(1).min(lines.len());
        let last = maybe(&given[1], whole)?.unwrap_or(lines.len()).clamp(first, lines.len());
        let lines = lines[first..last].iter().map(|line| V::Text(line.as_str().into())).collect();
        Ok(V::List(heap.list_from(lines)?))
    })?;
    give("__hex_selection", &[], |host, heap, _| {
        let screen = host.screen.borrow();
        let Some(caret) = screen.snapshot.caret else { return Ok(V::Null) };
        let from = placed(heap, screen.snapshot.selection_from.unwrap_or(caret))?;
        let to = placed(heap, screen.snapshot.selection_to.unwrap_or(caret))?;
        let caret = placed(heap, caret)?;
        let text = V::Text(screen.snapshot.selection_text.as_str().into());
        object(heap, [("text", text), ("from", from), ("to", to), ("caret", caret)])
    })?;
    give("__hex_select", &[("from", "Position"), ("to", "Position")], |host, heap, given| {
        let (from, to) = (position(heap, &given[0])?, position(heap, &given[1])?);
        host.select(from, to)
    })?;
    give(
        "__hex_replace",
        &[("from", "Position"), ("to", "Position"), ("written", "text"), ("caret", "int?")],
        |host, heap, given| {
            let (from, to) = (position(heap, &given[0])?, position(heap, &given[1])?);
            host.replace(from, to, &text(&given[2])?, maybe(&given[3], whole)?)
        },
    )?;
    give("__hex_indent", &[], |host, _, _| Ok(V::Text(host.screen.borrow().indent.as_str().into())))?;
    give("__hex_problems", &[("file", "text"), ("found", "dynamic")], |host, heap, given| {
        let file = host.reach(&text(&given[0])?)?;
        let V::List(found) = &given[1] else { return Err(Error::WrongKind) };
        let found = heap.list(*found)?.iter().map(|one| {
            let at = position(heap, one)?;
            Ok(DiagnosticItem {
                path: file.clone(),
                line: at.line - 1,
                column: at.column - 1,
                length: 0,
                message: text(field(heap, one, "message")?)?,
                severity: match text(field(heap, one, "severity")?)?.as_str() {
                    "warning" => Severity::Warning,
                    "info" => Severity::Info,
                    _ => Severity::Error,
                },
            })
        });
        let found = found.collect::<Given<_>>()?;
        host.ask(Ask::Problems { file, found })
    })?;

    give("__hex_open", &[("path", "text")], |host, _, given| {
        let path = host.reach(&text(&given[0])?)?;
        host.ask(Ask::Open(path))
    })?;
    give("__hex_exists", &[("path", "text")], |host, _, given| {
        Ok(V::Bool(host.reach(&text(&given[0])?)?.exists()))
    })?;
    give("__hex_read", &[("path", "text")], |host, _, given| {
        Ok(host.read(&text(&given[0])?)?.map_or(V::Null, |content| V::Text(content.into())))
    })?;
    give("__hex_data", &[("path", "text")], |host, heap, given| {
        let raw = text(&given[0])?;
        let Some(source) = host.read(&raw)? else { return Ok(V::Null) };
        let file = host.reach(&raw)?;
        let read = data::read(&source);
        let wrong = read.as_ref().err().map_or(&[][..], Vec::as_slice).iter().map(|wrong| {
            let (line, column) = place(&source, wrong.span.start);
            let (path, message) = (file.clone(), wrong.message.clone());
            DiagnosticItem { path, line, column, length: 0, message, severity: Severity::Error }
        });
        let found = wrong.collect();
        host.ask(Ask::Problems { file: file.clone(), found })?;
        read.map_or(Ok(V::Null), |data| read_block(heap, &data.entries))
    })?;
    give("__hex_write", &[("path", "text"), ("content", "text")], |host, _, given| {
        host.write(&text(&given[0])?, &text(&given[1])?)
    })?;
    give("__hex_find_up", &[("from", "text"), ("name", "text")], |host, _, given| {
        let (from, name) = (host.reach(&text(&given[0])?)?, text(&given[1])?);
        let mut roots = host.screen.borrow().snapshot.roots.clone();
        roots.push(host.folder.clone());
        Ok(find_up(&from, &name, &roots).map_or(V::Null, |folder| V::Text(spoken_path(&folder.join(name)).into())))
    })?;
    give("__hex_copy", &[("content", "text")], |host, _, given| {
        let content = text(&given[0])?;
        host.ask(Ask::Copy(content))
    })?;

    give("__hex_menu", &[("choices", "dynamic"), ("about", "dynamic")], |host, heap, given| {
        let choices = texts(heap, &given[0])?;
        let mut about = maybe(&given[1], |about| texts(heap, about))?.unwrap_or_default();
        about.resize(choices.len(), String::new());
        let (waits, token) = waits(heap)?;
        host.ask(Ask::Menu { waits, choices: choices.into_iter().zip(about).collect() })?;
        Ok(token)
    })?;
    give(
        "__hex_prompt",
        &[("title", "text"), ("message", "text"), ("value", "text"), ("button", "text")],
        |host, heap, given| {
            let [title, message, value, button] = [0, 1, 2, 3].map(|at| text(&given[at]));
            let (waits, token) = waits(heap)?;
            host.ask(Ask::Prompt { waits, title: title?, message: message?, value: value?, button: button? })?;
            Ok(token)
        },
    )?;

    give("__hex_timer", &[("number", "int"), ("time", "duration"), ("again", "bool")], |host, _, given| {
        let V::Int(number) = given[0] else { return Err(Error::WrongKind) };
        let every = time(&given[1])?.max(SHORTEST_TIMER);
        let due = Instant::now().checked_add(every);
        let due = due.ok_or_else(|| Error::Failed("that is too long to wait for".to_owned()))?;
        host.timers.push(Timer { number, every, due, repeats: given[2] == V::Bool(true), failures: 0 });
        Ok(V::Null)
    })?;
    give("__hex_listen", &[("event", "text"), ("number", "int"), ("path", "text?")], |host, _, given| {
        let V::Int(number) = given[1] else { return Err(Error::WrongKind) };
        let name = text(&given[0])?;
        let event = Event::of(&name).ok_or_else(|| Error::Failed(format!("nothing in Hex is called '{name}'")))?;
        let path = maybe(&given[2], text)?.map(|path| host.reach(&path)).transpose()?;
        let watched = path.map(|path| Watched { stamp: file_stamp(&path), path, changed: None });
        host.listeners.push(Listener { event, number, failures: 0, watched });
        Ok(V::Null)
    })
}

/// Paths have `/` in a script, whatever system it runs on.
fn spoken_path(path: &Path) -> String {
    let path = dunce::simplified(path).to_string_lossy();
    if cfg!(windows) { path.replace('\\', "/") } else { path.into_owned() }
}
