//! `debug`: programs, tests and games under a debugger, in every language that has one here.
//!
//! What a chat starts is its own: nobody else's breakpoints stop it, and it ends with the chat. When it has nothing of its own it
//! looks into the game that the person plays. Then it uses the person's own session, so they see where the game stands and what was
//! set in it.

mod costs;
mod program;

use std::collections::{BTreeMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use horizon::bridge::drive::{Drive, Run};
use horizon_agent::answer::{Lines, short};
use horizon_agent::place::real;
use horizon_agent::{Cancel, Project as _, code};
use horizon_tooling::dap_session::{DebugAnswer, DebugBreakpoint, DebugEventKind, DebugFrame, DebugScope, DebugState, DebugVariable};
use horizon_tooling::{AttachOptions, DebugSession, HIDL_KIND, LaunchOptions, PendingDebugRequest};
use serde::Deserialize;
use serde_json::Value;

use super::desk::Desk;
use super::game::Game;
use super::play::{Slot, end_of_test, held, new_lines, table};
use super::run::Step;
use crate::app::HexApp;
use crate::app::session::rust_hex_data_dir;
use crate::testing::debugged::{self, Ready};
use crate::testing::{TestCase, TestProject};
use crate::tools::browser::Opener;
use crate::tools::catalog::ProjectKind;
use crate::tools::debug::DebugLaunchConfig;
use crate::tools::java;
use crate::tools::launch::{LaunchConfiguration, LaunchRefusal};
use crate::tools::programs::Started;

/// How long an answer waits for the program to stop. It may go on longer, and then the answer says that it runs.
const FOR_A_STOP: Duration = Duration::from_secs(45);
/// How long a program that has just begun may write nothing before the answer says that it runs. A server only waits for somebody.
const QUIET: Duration = Duration::from_secs(10);
/// How long the debugger may take to answer a question about a program that stands still.
const FOR_AN_ANSWER: Duration = Duration::from_secs(20);
/// How long a debugger may take to start a program.
const FOR_THE_START: Duration = Duration::from_secs(60);
/// How long building the program may take.
const TO_BUILD: Duration = Duration::from_secs(30 * 60);
/// Ticks that `continue` lets go by in a game when nothing stops it.
const TICKS: u32 = 600;
/// How often `watch` notes the values in a program, or for how many ticks in a game.
const TIMES: u32 = 20;
const MOST_FRAMES: usize = 12;
const MOST_VALUES: usize = 40;
/// Values inside of another one that are shown without being asked for.
const MOST_INSIDE: usize = 12;
const LONGEST_VALUE: usize = 200;
/// Lines that a program wrote and that no answer had yet.
const MOST_SAID: usize = 400;
/// Lines that `log` still has.
const MOST_WROTE: usize = 4000;
/// Letters of the reason why a program doesn't start, which may be the errors of all its files.
const LONGEST_REASON: usize = 2400;
/// Stands in front of what a watched line logs, to tell it from what the program writes.
const WATCHED: &str = "\u{1}hex\u{1}";
/// Between two of the values that a watched line logs.
const NEXT: &str = " \u{1} ";

/// A test that has begun and waits for a debugger, with the program that started it.
enum Waiting {
    /// The debugger goes into the process with this number.
    Process(u32, Started),
    /// The launch says where the test listens.
    Listens(Started),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Do {
    Start,
    Attach,
    Break,
    Clear,
    Continue,
    Pause,
    Over,
    Into,
    Out,
    Back,
    Read,
    Set,
    Watch,
    Threads,
    Stop,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Asked {
    #[serde(rename = "do")]
    what: Do,
    path: Option<String>,
    line: Option<u32>,
    condition: Option<String>,
    log: Option<String>,
    on_change: Option<String>,
    target: Option<String>,
    #[serde(default)]
    args: Vec<String>,
    input: Option<String>,
    #[serde(default)]
    expressions: Vec<String>,
    value: Option<String>,
    ticks: Option<u32>,
    frame: Option<usize>,
    thread: Option<i32>,
}

/// Where the lines of a chat's breakpoints are, from 0. They are kept from one start to the next.
pub(super) type Stops = BTreeMap<PathBuf, Vec<DebugBreakpoint>>;

/// Where a program stands and why.
#[derive(Debug, Clone, Default)]
pub(crate) struct Stand {
    /// Counts the stops, to tell a new one from the one before.
    pub(crate) stops: u64,
    pub(crate) reason: String,
    pub(crate) frames: Vec<DebugFrame>,
    /// What went wrong, if something did.
    pub(crate) fault: Option<String>,
    /// Whose script it is, in a game.
    pub(crate) entity: Option<String>,
    pub(crate) is_stopped: bool,
    pub(crate) ended: Option<String>,
}

/// What a session looks into.
enum Whose {
    /// A program that belongs to the session.
    Program,
    /// The chat's own game.
    Game,
    /// The game that the person plays, by the number of its process. Its session is theirs.
    Persons(u32),
}

/// What a chat debugs.
pub(super) struct Debugged {
    session: Arc<DebugSession>,
    whose: Whose,
    what: String,
    stand: Stand,
    /// The function of the stack that is read, 0 is the one that runs.
    frame: usize,
    said: VecDeque<String>,
    left_out: usize,
    /// The same, also when an answer had them.
    wrote: VecDeque<String>,
    /// It ended with an error.
    failed: bool,
    start: Option<DebugLaunchConfig>,
    page: Opener,
    /// What started the process, such as `dotnet test`.
    _runner: Option<Started>,
}

impl Drop for Debugged {
    fn drop(&mut self) {
        if matches!(self.whose, Whose::Persons(_)) {
            return;
        }
        let session = Arc::clone(&self.session);
        // The last answer of an adapter may take a moment, and nobody waits for it.
        std::thread::spawn(move || session.dispose());
    }
}

/// How a path is written, for the debugger and for the person's files.
fn plain(path: &Path) -> String {
    dunce::simplified(path).to_string_lossy().into_owned()
}

/// Where the breakpoints are, as a debugger takes them.
fn placed(stops: &Stops) -> Vec<(String, Vec<DebugBreakpoint>)> {
    stops.iter().map(|(path, set)| (plain(path), set.clone())).collect()
}

impl Debugged {
    fn new(session: DebugSession, whose: Whose, what: String) -> Self {
        Self { session: Arc::new(session), whose, what, stand: Stand::default(), frame: 0, said: VecDeque::new(), left_out: 0, wrote: VecDeque::new(), failed: false, start: None, page: Opener::default(), _runner: None }
    }

    pub(super) const fn is_in_own_game(&self) -> bool {
        matches!(self.whose, Whose::Game)
    }

    fn say(&mut self, text: &str) {
        self.wrote.extend(text.lines().map(str::to_owned));
        self.wrote.drain(..self.wrote.len().saturating_sub(MOST_WROTE));
        self.said.extend(text.lines().filter(|line| !line.is_empty()).map(str::to_owned));
        let over = self.said.len().saturating_sub(MOST_SAID);
        self.said.drain(..over);
        self.left_out += over;
    }

    /// Takes over what the session has to tell.
    fn take_news(&mut self) {
        while let Some(event) = self.session.take_event() {
            match event.kind {
                DebugEventKind::Stopped => {
                    let fault = event.exception.map(|fault| match (fault.type_name.as_str(), fault.message.as_str()) {
                        ("", message) => message.to_owned(),
                        (name, "") => name.to_owned(),
                        (name, message) => format!("{name}: {message}"),
                    });
                    let reason = match &event.condition_failed {
                        Some(failed) => format!("the condition {} can't be read: {}", failed.condition, failed.error.as_deref().or(failed.came_to.as_deref()).unwrap_or("it is neither true nor false")),
                        None => event.text,
                    };
                    let entity = event.entity.map(|entity| entity.name);
                    self.stand = Stand { stops: self.stand.stops + 1, reason, frames: event.frames, fault, entity, is_stopped: true, ended: None };
                    self.frame = 0;
                }
                DebugEventKind::Continued => {
                    self.stand.is_stopped = false;
                    self.stand.fault = None;
                }
                // A game says what it prints over its own link.
                DebugEventKind::Output if matches!(self.whose, Whose::Program) => {
                    if let Some((_, text)) = event.output() {
                        let text = text.to_owned();
                        self.page.read(&text);
                        self.say(&text);
                    }
                }
                DebugEventKind::Ended => {
                    let why = event.text.trim();
                    self.stand.is_stopped = false;
                    self.failed = event.exit_code != 0;
                    self.stand.ended = Some(if why.is_empty() { format!("with exit code {}", event.exit_code) } else { why.to_owned() });
                }
                DebugEventKind::Output | DebugEventKind::BreakpointsChanged => {}
            }
        }
        if let Some(said) = self.page.open(&self.session) {
            self.say(&said);
        }
        if self.stand.ended.is_none()
            && let Some(why) = self.session.failed()
        {
            self.stand.is_stopped = false;
            self.failed = true;
            self.stand.ended = Some(why);
        }
    }
}

/// A chat's debugger at work, with everything that has to go on while it waits for something.
pub(super) struct Hand<'a> {
    desk: &'a Desk,
    debugged: &'a mut Debugged,
    game: Option<&'a mut Game>,
    cancel: &'a Cancel,
}

impl Hand<'_> {
    /// Lets the other side go on for a moment and takes what it said.
    fn wait_a_little(&mut self) -> Result<(), String> {
        if self.cancel.is_stopped() {
            return Err("Stopped.".to_owned());
        }
        match self.debugged.whose {
            Whose::Program => std::thread::sleep(Duration::from_millis(5)),
            Whose::Game => self.game.as_mut().ok_or("Your game has ended.")?.listen(Duration::from_millis(5))?,
            Whose::Persons(process) => {
                self.desk.host.wake();
                std::thread::sleep(Duration::from_millis(20));
                let stand = self.desk.host.in_window(move |hex| hex.agent_stand(process))?;
                let stand = stand.ok_or("The person's game has ended, or they stopped its debugger.")?;
                if stand.stops != self.debugged.stand.stops {
                    self.debugged.frame = 0;
                }
                self.debugged.stand = stand;
                return Ok(());
            }
        }
        self.debugged.take_news();
        Ok(())
    }

    fn answer(&mut self, asked: PendingDebugRequest) -> Result<DebugAnswer, String> {
        let end = Instant::now() + FOR_AN_ANSWER;
        loop {
            match asked.try_take() {
                Some(DebugAnswer::Failed(why)) => return Err(why),
                Some(answer) => return Ok(answer),
                None if Instant::now() > end => {
                    asked.cancel();
                    return Err("The debugger doesn't answer.".to_owned());
                }
                None => self.wait_a_little()?,
            }
        }
    }

    /// Waits until the program stops after `before` stops, or ends. False when it does neither for long enough.
    fn until_stopped(&mut self, before: u64, patience: Duration) -> Result<bool, String> {
        let end = Instant::now() + patience;
        loop {
            self.wait_a_little()?;
            let stand = &self.debugged.stand;
            if stand.stops > before && stand.is_stopped || stand.ended.is_some() {
                return Ok(true);
            }
            if Instant::now() > end {
                return Ok(false);
            }
        }
    }

    /// The same for a program that has just begun, but only for as long as it writes something now and then.
    fn until_stopped_or_quiet(&mut self) -> Result<(), String> {
        let (end, mut wrote) = (Instant::now() + FOR_A_STOP, 0);
        while !self.until_stopped(0, QUIET)? {
            let now = self.debugged.said.len() + self.debugged.left_out;
            if now == wrote || Instant::now() > end {
                break;
            }
            wrote = now;
        }
        Ok(())
    }

    /// Whether a tick of the chat's own game isn't over, because a script stands still in it or is about to go on.
    fn is_held(&mut self) -> Result<bool, String> {
        let game = self.game.as_mut().ok_or("Your game has ended.")?;
        let told = game.drive(Drive::Run(Run::default()), self.cancel)?;
        self.debugged.take_news();
        Ok(told["held"] == true)
    }

    /// Whether a game of the chat's own stands where only a call lets it go on, and not in a script.
    fn waits_for_ticks(&self) -> bool {
        let stand = &self.debugged.stand;
        self.debugged.is_in_own_game() && !stand.is_stopped && stand.ended.is_none()
    }

    /// Takes in a stop that an earlier call has brought about. The game says that it stands in a script before its debugger does.
    fn hears_of_a_stop(&mut self) -> Result<(), String> {
        if self.waits_for_ticks() && self.is_held()? && !self.debugged.stand.is_stopped {
            self.until_stopped(self.debugged.stand.stops, FOR_AN_ANSWER)?;
        }
        Ok(())
    }

    /// Goes on with what the session was told, until something stops it. In a game of the chat's own that needs ticks, which only
    /// go by when they are asked for.
    fn go_on(&mut self, before: u64, ticks: u32) -> Result<(), String> {
        if !self.debugged.is_in_own_game() {
            self.until_stopped(before, FOR_A_STOP)?;
            return Ok(());
        }
        let end = Instant::now() + FOR_A_STOP;
        // First the tick that it stands in comes to its end, or to the next stop.
        while self.is_held()? {
            if self.debugged.stand.stops > before && self.debugged.stand.is_stopped || Instant::now() > end {
                return Ok(());
            }
            self.wait_a_little()?;
        }
        let game = self.game.as_mut().ok_or("Your game has ended.")?;
        if ticks == 0 || self.debugged.stand.stops > before || game.known.test.is_some() {
            return Ok(());
        }
        let told = game.drive(Drive::Run(Run { ticks, ..Run::default() }), self.cancel)?;
        if matches!(told["stopped"].as_str(), Some("breakpoint" | "fault")) {
            // The debugger says so in a message of its own.
            self.until_stopped(before, FOR_AN_ANSWER)?;
        }
        self.debugged.take_news();
        Ok(())
    }

    /// Whoever wants to go on from an error that nothing catches hears what can be done in its place.
    fn is_not_at_an_error(&mut self) -> Result<(), String> {
        let Debugged { stand, said, whose, .. } = &mut *self.debugged;
        // The session says that its debugger refused in the reason of the stop that it gives back.
        if stand.fault.is_none() || !stand.reason.contains(" failed: ") {
            return Ok(());
        }
        said.pop_back_if(|line| line.starts_with("Could not "));
        Err(match whose {
            Whose::Program => "An error ended it at this line, so it can't go on from there. back shows the steps before it. Repair the code, and crash with try_again starts it again.".to_owned(),
            _ => format!("A script failed at this line, so the game can't go on from there. {}", super::past::AFTER_A_REPAIR),
        })
    }

    fn frame(&self) -> Result<&DebugFrame, String> {
        let stand = &self.debugged.stand;
        if !stand.is_stopped {
            return Err("It doesn't stand still, so there is nothing to read. pause or a breakpoint stops it.".to_owned());
        }
        stand.frames.get(self.debugged.frame).ok_or_else(|| format!("The stack has {} functions.", stand.frames.len()))
    }

    fn scopes(&mut self) -> Result<Vec<DebugScope>, String> {
        let asked = self.debugged.session.scopes(self.frame()?.id);
        match self.answer(asked)? {
            DebugAnswer::Scopes(scopes) => Ok(scopes),
            _ => Err("The debugger didn't say which values there are.".to_owned()),
        }
    }

    fn inside(&mut self, reference: i32) -> Result<Vec<DebugVariable>, String> {
        let asked = self.debugged.session.variables(reference, false, None, None, None);
        match self.answer(asked)? {
            DebugAnswer::Variables(values) => Ok(values),
            _ => Err("The debugger didn't say what is in it.".to_owned()),
        }
    }

    fn evaluate(&mut self, expression: &str) -> Result<DebugVariable, String> {
        let asked = self.debugged.session.evaluate(expression, self.frame()?.id, "watch");
        match self.answer(asked)? {
            DebugAnswer::Evaluated(it) => match (it.value, it.error) {
                (Some(value), _) => Ok(value),
                (None, why) => Err(why.unwrap_or_else(|| "it has no value".to_owned())),
            },
            _ => Err("the debugger doesn't know it".to_owned()),
        }
    }

    // ---- what an answer says ---------------------------------------------------------------

    fn place(&self, frame: &DebugFrame) -> String {
        match &frame.file {
            Some(file) => format!("{}:{}", self.desk.folders().show(&real(Path::new(file)).unwrap_or_else(|| file.into())), frame.line + 1),
            None => "no source".to_owned(),
        }
    }

    /// The line it stands in, with those around it.
    fn source(&self, frame: &DebugFrame) -> String {
        let Some(text) = frame.file.as_ref().and_then(|file| self.desk.text(&real(Path::new(file)).unwrap_or_else(|| file.into())).ok()) else {
            return String::new();
        };
        let at = frame.line as usize;
        let lines = text.lines().enumerate().skip(at.saturating_sub(2)).take(at.min(2) + 3);
        lines.map(|(number, line)| format!("\n{} {:>4} | {}", if number == at { ">" } else { " " }, number + 1, short(line, 200))).collect()
    }

    /// A value as one line, and what is in it below when its own text says little.
    fn show(&mut self, value: &DebugVariable, indent: &str, deep: usize, lines: &mut Lines) {
        lines.push(&format!("{indent}{}", row(value)));
        if deep == 0 || value.reference <= 0 {
            return;
        }
        let Ok(inside) = self.inside(value.reference) else { return };
        let most = if deep > 1 { MOST_VALUES } else { MOST_INSIDE };
        for value in inside.iter().take(most) {
            if deep > 1 {
                self.show(value, &format!("{indent}  "), deep - 1, lines);
            } else {
                lines.push(&format!("{indent}  {}", row(value)));
            }
        }
        if inside.len() > most {
            lines.push(&format!("{indent}  ... {} more", inside.len() - most));
        }
    }

    fn locals(&mut self) -> String {
        let scopes = match self.scopes() {
            Ok(scopes) => scopes,
            Err(why) => return format!("\nIts values can't be read: {why}"),
        };
        let mut lines = Lines::new(MOST_VALUES);
        // Registers and everything that a whole program has say nothing about this line.
        let wanted = scopes.iter().filter(|scope| !["regist", "global", "static", "special", "function", "class", "module"].iter().any(|word| scope.name.to_lowercase().contains(word)));
        for scope in wanted {
            let Ok(values) = self.inside(scope.reference) else { continue };
            if values.is_empty() {
                continue;
            }
            lines.push(&format!("{}:", scope.name));
            for value in &values {
                let says_little = value.value.is_empty() || value.type_name.as_deref() == Some(value.value.as_str()) || value.value.starts_with(['{', '<']) && value.value.len() < 40;
                self.show(value, "  ", usize::from(says_little && values.len() < 30), &mut lines);
            }
        }
        format!("\n{}", lines.finish("read with expressions shows more of one."))
    }

    /// Everything about where it stands, which is the end of every answer.
    fn told(&mut self) -> String {
        let stand = self.debugged.stand.clone();
        let mut said = match (&stand.ended, stand.is_stopped) {
            (Some(why), _) => format!("{} has ended, {why}.", self.debugged.what),
            (None, false) if self.debugged.is_in_own_game() => match self.game.as_ref().and_then(|game| game.known.test.as_ref()) {
                Some(test) => format!("{} The game stands where the test ended, and start plays it again.", end_of_test(test)),
                None => format!("{} went on and nothing stopped it.", self.debugged.what),
            },
            (None, false) => format!("{} runs. continue waits for its next stop, pause stops it now.", self.debugged.what),
            (None, true) => {
                let mut said = format!("{} stands still", self.debugged.what);
                if let Some(frame) = stand.frames.get(self.debugged.frame) {
                    said += &format!(" at {} in {}", self.place(frame), frame.name);
                }
                if let Some(entity) = &stand.entity {
                    said += &format!(" of {entity}");
                }
                if !stand.reason.is_empty() {
                    said += &format!(" ({})", stand.reason);
                }
                said.push('.');
                if let Some(fault) = &stand.fault {
                    said += &format!("\nIt failed: {}", short(fault, 1200));
                }
                if let Some(frame) = stand.frames.get(self.debugged.frame) {
                    said += &self.source(frame);
                }
                if stand.frames.len() > 1 {
                    said += "\nStack:";
                    for (at, frame) in stand.frames.iter().take(MOST_FRAMES).enumerate() {
                        said += &format!("\n{} {at} {} at {}", if at == self.debugged.frame { ">" } else { " " }, short(&frame.name, 120), self.place(frame));
                    }
                    if stand.frames.len() > MOST_FRAMES {
                        said += &format!("\n  ... {} more", stand.frames.len() - MOST_FRAMES);
                    }
                }
                said += &self.locals();
                said
            }
        };
        if !self.debugged.said.is_empty() {
            let left_out = std::mem::take(&mut self.debugged.left_out) + self.debugged.said.len().saturating_sub(40);
            said += "\nIt wrote:";
            if left_out > 0 {
                said += &format!("\n({left_out} lines before)");
            }
            let skipped = self.debugged.said.len().saturating_sub(40);
            for line in self.debugged.said.drain(..).skip(skipped) {
                said += &format!("\n{}", short(&line, 400));
            }
        }
        if let Some(game) = self.game.as_mut() {
            said += &new_lines(&mut game.known);
        }
        said
    }

    // ---- breakpoints -----------------------------------------------------------------------

    /// Tells the debugger which breakpoints a file has now, and says what came of the one in `line`, counted from 0.
    fn set_stops(&mut self, path: &Path, set: Vec<DebugBreakpoint>, line: Option<u32>) -> Result<String, String> {
        let file = plain(path);
        self.debugged.session.set_breakpoints(&file, set);
        let Some(line) = line else { return Ok(String::new()) };
        let end = Instant::now() + Duration::from_secs(3);
        loop {
            self.wait_a_little()?;
            match self.debugged.session.breakpoint_status(&file, line) {
                Some(status) if status.verified && status.bound_line != line => return Ok(format!(" The debugger moved it to line {}.", status.bound_line + 1)),
                Some(status) if status.verified => return Ok(String::new()),
                Some(status) if Instant::now() > end => {
                    let why = status.message.map(|why| format!(": {why}")).unwrap_or_default();
                    return Ok(format!(" It isn't in the program yet{why}."));
                }
                None if Instant::now() > end => return Ok(" The debugger hasn't confirmed it yet.".to_owned()),
                _ => {}
            }
        }
    }

    /// Stops the program where the value of an expression changes.
    fn stop_at_change(&mut self, expression: &str) -> Result<String, String> {
        let expression = expression.trim();
        let (inside, name) = match expression.rsplit_once('.') {
            Some((holder, name)) => (vec![self.evaluate(holder)?.reference], name),
            None => (self.scopes()?.iter().map(|scope| scope.reference).collect(), expression),
        };
        let mut place = (0, expression);
        for reference in inside.into_iter().filter(|reference| *reference > 0) {
            if self.inside(reference)?.iter().any(|value| value.name == name) {
                place = (reference, name);
                break;
            }
        }
        let asked = self.debugged.session.data_breakpoint_info(place.0, place.1, self.frame()?.id);
        let info = match self.answer(asked)? {
            DebugAnswer::DataBreakpointInfo(Some(info)) if info.data_id.is_some() => info,
            DebugAnswer::DataBreakpointInfo(Some(info)) if !info.description.is_empty() => return Err(format!("{expression} can't be watched: {}", info.description)),
            _ => return Err(format!("This debugger can't stop where {expression} changes. A condition at the lines that write it can.")),
        };
        let asked = self.debugged.session.add_data_breakpoint(&info, "write");
        match self.answer(asked)? {
            DebugAnswer::DataBreakpointsSet(false) => Err(format!("The debugger didn't take {expression}.")),
            _ => Ok(format!("It stops where {expression} changes.")),
        }
    }

    fn change_value(&mut self, expression: &str, value: &str) -> Result<(), String> {
        let frame = self.frame()?.id;
        if let Ok(asked) = self.debugged.session.set_expression(expression, value, frame) {
            return self.answer(asked).map(drop);
        }
        // The others change a value by its name in what holds it.
        let (holders, name) = match expression.rsplit_once('.') {
            Some((holder, name)) => (vec![self.evaluate(holder)?.reference], name),
            None => (self.scopes()?.iter().map(|scope| scope.reference).collect(), expression),
        };
        for reference in holders.into_iter().filter(|reference| *reference > 0) {
            if self.inside(reference)?.iter().any(|it| it.name == name) {
                let asked = self.debugged.session.set_variable(reference, name, value)?;
                return self.answer(asked).map(drop);
            }
        }
        Err(format!("There is no value {expression} here that can be changed."))
    }

    /// Notes values each time a line of the program is reached, without stopping there.
    fn watch_line(&mut self, stops: &Stops, path: &Path, line: u32, expressions: &[String], times: u32) -> Result<String, String> {
        let file = plain(path);
        let own = stops.get(path).cloned().unwrap_or_default();
        let mut set: Vec<DebugBreakpoint> = own.iter().filter(|stop| stop.line != line).cloned().collect();
        let log = expressions.iter().map(|it| format!("{{{it}}}")).collect::<Vec<_>>().join(NEXT);
        set.push(DebugBreakpoint { log_message: Some(format!("{WATCHED}{log}")), ..DebugBreakpoint::at(line) });
        self.debugged.session.set_breakpoints(&file, set);
        let before = self.debugged.stand.stops;
        if self.debugged.stand.is_stopped {
            self.debugged.session.continue_execution();
        }
        let end = Instant::now() + FOR_A_STOP;
        let mut rows: Vec<String> = Vec::new();
        while rows.len() < times as usize && Instant::now() < end {
            self.wait_a_little()?;
            let said = std::mem::take(&mut self.debugged.said);
            for text in said {
                match text.split_once(WATCHED) {
                    Some((_, values)) => rows.push(format!("{} | {}", rows.len() + 1, values.split(NEXT).map(|value| short(value.trim(), LONGEST_VALUE)).collect::<Vec<_>>().join(" | "))),
                    None => self.debugged.said.push_back(text),
                }
            }
            let stand = &self.debugged.stand;
            if stand.stops > before && stand.is_stopped || stand.ended.is_some() {
                break;
            }
        }
        rows.truncate(times as usize);
        self.debugged.session.set_breakpoints(&file, own);
        let table = if rows.is_empty() { format!("Line {} wasn't reached.", line + 1) } else { format!("time | {}\n{}", expressions.join(" | "), rows.join("\n")) };
        Ok(table)
    }
}

fn row(value: &DebugVariable) -> String {
    let kind = value.type_name.as_deref().filter(|kind| !kind.is_empty() && *kind != value.value).map(|kind| format!(": {}", short(kind, 80))).unwrap_or_default();
    format!("{}{kind} = {}", value.name, short(&value.value.replace('\n', "\\n"), LONGEST_VALUE))
}

/// What `start` means with this target.
enum Target {
    Scene(Option<String>),
    Test(TestProject, TestCase),
    Program(Box<LaunchConfiguration>),
}

fn refused(refusal: LaunchRefusal) -> String {
    match refusal {
        LaunchRefusal::NotTrusted => "This folder isn't trusted, so nothing of it is started. The person can trust it in Hex.".to_owned(),
        other => other.to_string(),
    }
}

impl Desk {
    /// Answers `debug`.
    pub(super) fn debug(&self, asked: Value, cancel: &Cancel) -> Result<String, String> {
        let asked: Asked = code::arguments(asked)?;
        let slot = self.slot();
        let mut slot = held(&slot);
        let slot = &mut *slot;
        slot.forget_gone();
        match asked.what {
            Do::Start => return self.start_debugging(slot, &asked, cancel),
            Do::Attach => {
                slot.debugged = Some(self.attach(slot, cancel)?);
            }
            Do::Break if asked.on_change.is_none() => return self.stop_at_line(slot, &asked, cancel),
            Do::Clear => return self.clear_stops(slot, &asked, cancel),
            Do::Stop => {
                return Ok(match slot.debugged.take() {
                    Some(debugged) if debugged.is_in_own_game() => "The debugger left your game, which stands where it was.".to_owned(),
                    Some(debugged) => {
                        if let Whose::Persons(process) = debugged.whose {
                            self.host.in_window(move |hex| hex.agent_leaves_game(process))?;
                        }
                        format!("{} isn't debugged any more.", debugged.what)
                    }
                    None => "Nothing was debugged.".to_owned(),
                });
            }
            // Whoever runs a game and asks about its values means that one.
            _ if slot.debugged.is_none() && (slot.played.is_some() || self.host.in_window(|hex| hex.engine_child_id())?.is_some()) => {
                slot.debugged = Some(self.attach(slot, cancel)?);
            }
            _ => {}
        }
        let Slot { played, stops, debugged, .. } = slot;
        let debugged = debugged.as_mut().ok_or("Nothing is debugged. start begins a program, a test or a scene, and attach looks into the game that runs.")?;
        let game = if debugged.is_in_own_game() { played.as_mut() } else { None };
        let mut hand = Hand { desk: self, debugged, game, cancel };
        hand.wait_a_little()?;
        hand.hears_of_a_stop()?;
        if let Some(frame) = asked.frame {
            hand.debugged.frame = frame;
            hand.frame()?;
        }
        let head = self.carry_out(&mut hand, stops, &asked)?;
        Ok(match (head, asked.what) {
            (Some(said), Do::Threads | Do::Break) => said,
            (Some(said), Do::Read) if !asked.expressions.is_empty() => said,
            (Some(said), _) => format!("{said}\n{}", hand.told()),
            (None, Do::Attach) if hand.waits_for_ticks() => {
                format!("{} has a debugger now. It stands between two ticks, and play with run, send_input or continue lets it go on to a breakpoint.", hand.debugged.what)
            }
            (None, _) => hand.told(),
        })
    }

    /// Does one thing with what is debugged. What it gives stands in front of where the program stands then.
    fn carry_out(&self, hand: &mut Hand<'_>, stops: &Stops, asked: &Asked) -> Result<Option<String>, String> {
        let before = hand.debugged.stand.stops;
        let is_stopped = hand.debugged.stand.is_stopped;
        let must_stand = || if is_stopped { Ok(()) } else { Err("It doesn't stand still. pause or a breakpoint stops it.".to_owned()) };
        let session = Arc::clone(&hand.debugged.session);
        match asked.what {
            Do::Continue => {
                if is_stopped {
                    session.continue_execution();
                    hand.debugged.stand.is_stopped = false;
                }
                hand.go_on(before, asked.ticks.unwrap_or(TICKS))?;
                hand.is_not_at_an_error()?;
            }
            Do::Pause => {
                if hand.debugged.is_in_own_game() {
                    return Err("Your game stands still between two calls. A breakpoint stops it inside of a script.".to_owned());
                }
                if !is_stopped {
                    session.pause();
                    hand.until_stopped(before, FOR_AN_ANSWER)?;
                }
            }
            Do::Over | Do::Into | Do::Out => {
                must_stand()?;
                match asked.what {
                    Do::Over => session.step_over(),
                    Do::Into => session.step_in(),
                    _ => session.step_out(),
                }
                hand.debugged.stand.is_stopped = false;
                // A step out of the last function of a tick goes on in the next one.
                hand.go_on(before, 1)?;
                hand.is_not_at_an_error()?;
            }
            Do::Back => {
                must_stand()?;
                if !matches!(hand.debugged.whose, Whose::Program) {
                    return Err("A game goes back by whole ticks. time_travel with who_changed says which line wrote a value, and to goes to a tick.".to_owned());
                }
                if !session.can_step_back() {
                    return Err("This debugger can't go back, only that of HIDL can. A breakpoint further up and start get there again.".to_owned());
                }
                session.step_back();
                hand.debugged.stand.is_stopped = false;
                hand.until_stopped(before, FOR_AN_ANSWER)?;
            }
            Do::Read if asked.expressions.is_empty() => {}
            Do::Read => {
                must_stand()?;
                let mut lines = Lines::new(MOST_VALUES * 3);
                for expression in &asked.expressions {
                    match hand.evaluate(expression) {
                        Ok(mut value) => {
                            value.name.clone_from(expression);
                            hand.show(&value, "", 2, &mut lines);
                        }
                        Err(why) => _ = lines.push(&format!("{expression} can't be read: {}", short(&why, 300))),
                    }
                }
                return Ok(Some(lines.finish("Ask for a part of it.")));
            }
            Do::Set => {
                must_stand()?;
                let (Some(expression), Some(value)) = (asked.expressions.first(), &asked.value) else {
                    return Err("set needs one expression and its new value.".to_owned());
                };
                hand.change_value(expression, value)?;
                let now = hand.evaluate(expression).map_or_else(|_| value.clone(), |now| now.value);
                return Ok(Some(format!("{expression} is {} now.", short(&now, LONGEST_VALUE))));
            }
            Do::Break => {
                must_stand()?;
                let expression = asked.on_change.as_deref().unwrap_or_default();
                return hand.stop_at_change(expression).map(Some);
            }
            Do::Threads => {
                if let Some(thread) = asked.thread {
                    must_stand()?;
                    return match hand.answer(session.select_thread(thread))? {
                        DebugAnswer::ThreadSelected(Some(frames)) => {
                            (hand.debugged.stand.frames, hand.debugged.frame) = (frames, 0);
                            Ok(Some(hand.told()))
                        }
                        _ => Err(format!("There is no thread {thread} that stands still.")),
                    };
                }
                let DebugAnswer::Threads(threads) = hand.answer(session.threads())? else { return Err("The debugger didn't name its threads.".to_owned()) };
                let chosen = session.selected_thread();
                let rows = threads.iter().map(|it| format!("{} {} {}", if it.id == chosen { ">" } else { " " }, it.id, it.name));
                return Ok(Some(format!("{} threads. thread with a number looks at another one.\n{}", threads.len(), rows.collect::<Vec<_>>().join("\n"))));
            }
            Do::Watch => {
                if asked.expressions.is_empty() {
                    return Err("watch needs expressions.".to_owned());
                }
                let times = asked.ticks.unwrap_or(TIMES).clamp(1, 2000);
                return match hand.debugged.whose {
                    Whose::Game => {
                        // One that stands in a script goes on to the end of the tick first.
                        if is_stopped {
                            session.continue_execution();
                            hand.debugged.stand.is_stopped = false;
                            hand.go_on(before, 0)?;
                            hand.is_not_at_an_error()?;
                            if hand.debugged.stand.is_stopped {
                                return Err(format!("A breakpoint stops it again before the tick is over. clear takes it away, then watch follows the values.\n{}", hand.told()));
                            }
                        }
                        let run = Run { ticks: times, read: asked.expressions.clone(), every: Some(times.div_ceil(60).max(1)), ..Run::default() };
                        let game = hand.game.as_mut().ok_or("Your game has ended.")?;
                        let told = game.drive(Drive::Run(run), hand.cancel)?;
                        Ok(Some(table(&asked.expressions, &told["rows"]).trim_start().to_owned()))
                    }
                    Whose::Persons(_) => self.watch_persons(hand, &asked.expressions, times).map(Some),
                    Whose::Program => {
                        let (Some(path), Some(line)) = (&asked.path, asked.line) else {
                            return Err("In a program watch needs path and line, and notes the values each time that line is reached.".to_owned());
                        };
                        let path = self.folders().resolve(path)?;
                        hand.watch_line(stops, &path, line.max(1) - 1, &asked.expressions, times).map(Some)
                    }
                };
            }
            Do::Attach => {}
            Do::Start | Do::Clear | Do::Stop => {}
        }
        Ok(None)
    }

    /// The values of a game that goes on by itself, while it does.
    fn watch_persons(&self, hand: &mut Hand<'_>, expressions: &[String], ticks: u32) -> Result<String, String> {
        let mut persons = held(&self.host.games.persons);
        let game = persons.as_mut().ok_or("No game runs.")?;
        let mut rows = Vec::new();
        let first = game.known.tick;
        let end = Instant::now() + FOR_A_STOP;
        loop {
            let told = game.drive(Drive::Run(Run { read: expressions.to_vec(), ..Run::default() }), hand.cancel)?;
            let tick = game.known.tick;
            rows.extend(told["rows"].as_array().into_iter().flatten().cloned());
            if tick >= first + u64::from(ticks) || !game.known.running || Instant::now() > end || rows.len() >= 60 {
                break;
            }
            std::thread::sleep(Duration::from_secs_f64((f64::from(ticks) / game.known.rate / 30.0).clamp(0.01, 1.0)));
        }
        rows.dedup_by_key(|row| row["tick"].as_u64());
        Ok(table(expressions, &Value::Array(rows)).trim_start().to_owned())
    }

    fn stop_at_line(&self, slot: &mut Slot, asked: &Asked, cancel: &Cancel) -> Result<String, String> {
        let (Some(path), Some(line)) = (&asked.path, asked.line) else {
            return Err("break needs path and line, or on_change with an expression.".to_owned());
        };
        let path = self.folders().resolve(path)?;
        let count = self.text(&path)?.lines().count() as u32;
        if line == 0 || line > count {
            return Err(format!("{} has {count} lines.", self.folders().show(&path)));
        }
        let place = format!("{}:{line}", self.folders().show(&path));
        let line = line - 1;
        let filled = |text: &Option<String>| text.clone().filter(|text| !text.trim().is_empty());
        let stop = DebugBreakpoint { condition: filled(&asked.condition), log_message: filled(&asked.log), ..DebugBreakpoint::at(line) };
        if let Some(Debugged { whose: Whose::Persons(_), .. }) = &slot.debugged {
            // In the person's game they are breakpoints of the person, whose editor shows them.
            self.host.in_window(move |hex| hex.agent_sets_stop(&path, stop))?;
            return Ok(format!("The person's game has a breakpoint at {place} now, which their editor shows."));
        }
        let set = slot.stops.entry(path.clone()).or_default();
        set.retain(|it| it.line != line);
        set.push(stop);
        set.sort_by_key(|it| it.line);
        let set = set.clone();
        let how = match (&asked.condition, &asked.log) {
            (_, Some(_)) => "Each time it gets there it writes that, and goes on",
            (Some(_), None) => "It stops there when the condition is true",
            _ => "It stops there",
        };
        let Slot { played, debugged, .. } = slot;
        let more = match debugged.as_mut() {
            Some(debugged) if debugged.stand.ended.is_none() => {
                let game = if debugged.is_in_own_game() { played.as_mut() } else { None };
                Hand { desk: self, debugged, game, cancel }.set_stops(&path, set, Some(line))?
            }
            _ => " start, or attach for a game that runs, brings it there.".to_owned(),
        };
        Ok(format!("Breakpoint at {place}. {how}.{more}"))
    }

    fn clear_stops(&self, slot: &mut Slot, asked: &Asked, cancel: &Cancel) -> Result<String, String> {
        let path = asked.path.as_deref().map(|path| self.folders().resolve(path)).transpose()?;
        if let Some(Debugged { whose: Whose::Persons(_), .. }) = &slot.debugged {
            let path = path.ok_or("The breakpoints of the person's game are the person's, so name the path and the line of the one that is to go.")?;
            let line = asked.line.filter(|line| *line > 0).ok_or("The breakpoints of the person's game are the person's, so name the line of the one that is to go.")?;
            let gone = self.host.in_window(move |hex| hex.tools.debug.remove_breakpoint(&path, line - 1))?;
            return Ok(if gone { "It is gone." } else { "There was none." }.to_owned());
        }
        let line = asked.line.map(|line| line.max(1) - 1);
        let files: Vec<PathBuf> = slot.stops.keys().filter(|it| path.as_ref().is_none_or(|path| path == *it)).cloned().collect();
        let mut gone = 0;
        let mut now = Vec::new();
        for file in files {
            let set = slot.stops.entry(file.clone()).or_default();
            let before = set.len();
            set.retain(|stop| line.is_some_and(|line| stop.line != line));
            gone += before - set.len();
            now.push((file, set.clone()));
        }
        slot.stops.retain(|_, set| !set.is_empty());
        let Slot { played, debugged, .. } = slot;
        if let Some(debugged) = debugged.as_mut().filter(|debugged| debugged.stand.ended.is_none()) {
            let game = if debugged.is_in_own_game() { played.as_mut() } else { None };
            let mut hand = Hand { desk: self, debugged, game, cancel };
            for (file, set) in now {
                hand.set_stops(&file, set, None)?;
            }
            if path.is_none() {
                let asked = hand.debugged.session.clear_data_breakpoints();
                let _ = hand.answer(asked);
            }
        }
        Ok(format!("{gone} breakpoints are gone."))
    }

    // ---- beginnings ------------------------------------------------------------------------

    /// Looks into the chat's own game, or into the person's.
    fn attach(&self, slot: &mut Slot, cancel: &Cancel) -> Result<Debugged, String> {
        if let Some(game) = slot.played.as_mut() {
            let (input, output) = game.debugger()?;
            let session = DebugSession::over(input, output, None, false);
            let mut debugged = Debugged::new(session, Whose::Game, format!("Your game of {}", self.folders().show(&game.scene)));
            let mut options = AttachOptions::new(0);
            options.kind = HIDL_KIND.to_owned();
            options.patient = true;
            debugged.session.attach(options, placed(&slot.stops));
            let mut hand = Hand { desk: self, debugged: &mut debugged, game: Some(game), cancel };
            hand.until_begun()?;
            return Ok(debugged);
        }
        let process = self.host.in_window(|hex| hex.engine_child_id())?.ok_or("No game runs. start begins one of your own.")?;
        let session = self.host.in_window(move |hex| hex.agent_enters_game(process))??;
        let mut debugged = Debugged {
            session,
            whose: Whose::Persons(process),
            what: "The person's game".to_owned(),
            stand: Stand::default(),
            frame: 0,
            said: VecDeque::new(),
            left_out: 0,
            wrote: VecDeque::new(),
            failed: false,
            start: None,
            page: Opener::default(),
            _runner: None,
        };
        let mut hand = Hand { desk: self, debugged: &mut debugged, game: None, cancel };
        hand.until_begun()?;
        hand.wait_a_little()?;
        Ok(debugged)
    }

    /// The tests that are called like this, or have it in their name when none is called so.
    fn tests_called(&self, name: &str, cancel: &Cancel) -> Result<Vec<(TestProject, TestCase)>, String> {
        let (projects, _) = self.tests_on_disk(cancel)?;
        let with = |fits: &dyn Fn(&TestCase) -> bool| -> Vec<(TestProject, TestCase)> {
            let all = projects.iter().flat_map(|project| project.tests.iter().filter(|test| fits(test)).map(move |test| (project, test)));
            all.map(|(project, test)| (TestProject { tests: Vec::new(), ..project.clone() }, test.clone())).collect()
        };
        let same = with(&|test| test.full_name == name || test.name == name);
        let small = name.to_lowercase();
        Ok(if same.is_empty() { with(&|test| test.full_name.to_lowercase().contains(&small)) } else { same })
    }

    fn target(&self, name: Option<&str>, cancel: &Cancel) -> Result<Target, String> {
        let name = name.map(str::trim).filter(|name| !name.is_empty());
        let plays = self.hidl_game(None).is_ok_and(|root| crate::engine::publish::entry_scene(&root).is_some());
        let Some(name) = name else {
            if plays {
                return Ok(Target::Scene(None));
            }
            let chosen = self.host.in_window(|hex| hex.agent_launch(None))?;
            return chosen.map(|config| Target::Program(Box::new(config))).map_err(refused);
        };
        if name.ends_with(".scene.hor") || name.ends_with(".prefab.hor") {
            return Ok(Target::Scene(Some(name.to_owned())));
        }
        if let Ok(path) = self.folders().resolve(name)
            && path.is_file()
        {
            let is_script = path.extension().is_some_and(|ending| ending == "hor");
            if is_script && plays && !self.text(&path).is_ok_and(|text| text.contains("func main(")) {
                return Ok(Target::Scene(None));
            }
            let chosen = self.host.in_window(move |hex| hex.agent_launch(Some(&path)))?;
            return chosen.map(|config| Target::Program(Box::new(config))).map_err(refused);
        }
        let configs = self.host.in_window(|hex| hex.agent_launches())?;
        if let Some(config) = configs.iter().find(|config| config.name == name || config.id == name) {
            return Ok(Target::Program(Box::new(config.clone())));
        }
        let mut found = self.tests_called(name, cancel)?;
        match found.len() {
            1 => {
                let (project, test) = found.remove(0);
                Ok(Target::Test(project, test))
            }
            0 => {
                let names: Vec<&str> = configs.iter().map(|config| config.name.as_str()).take(12).collect();
                let names = if names.is_empty() { String::new() } else { format!(" Programs are {}.", names.join(", ")) };
                Err(format!("No scene, file, test or program is called {name}.{names}"))
            }
            many => {
                let names: Vec<&str> = found.iter().map(|(_, test)| test.full_name.as_str()).take(12).collect();
                Err(format!("{many} tests have that in their name. Which one: {}", names.join(", ")))
            }
        }
    }

    fn start_debugging(&self, slot: &mut Slot, asked: &Asked, cancel: &Cancel) -> Result<String, String> {
        // What was debugged before ends first, or it would hold the files that are built.
        if slot.debugged.as_ref().is_some_and(|debugged| matches!(debugged.whose, Whose::Program)) {
            slot.debugged = None;
        }
        let target = self.target(asked.target.as_deref(), cancel)?;
        if asked.input.is_some() && !matches!(target, Target::Program(_)) {
            return Err("input is what is typed into a terminal program. A game gets its keys and its text with send_input.".to_owned());
        }
        let (adapter, options, what, waits) = match target {
            Target::Scene(name) => return self.start_scene(slot, name.as_deref(), None, asked, cancel),
            Target::Test(project, test) => {
                let what = format!("The test {}", test.full_name);
                let (of, name) = (project.id.clone(), test.full_name.clone());
                let (seed, pythons) = self.host.in_window(move |hex| (hex.testing_controller().seed_of(&of, &name), hex.tools.pythons()))?;
                let of = project.clone();
                let java = self.host.in_window(move |hex| hex.testing_java(&of))?.map_err(|refusal| self.no_debugger(refusal))?;
                match debugged::ready(&project, &test, seed, &pythons, java.as_deref(), &|| cancel.is_stopped())? {
                    Ready::Scene { root, scene, test } => return self.start_scene(slot, Some(&root.join(scene).to_string_lossy()), Some(&test), asked, cancel),
                    Ready::Program { adapter, options } => (adapter.to_owned(), options, what, None),
                    Ready::Listens { port, options, runner } => {
                        let adapter = self.host.in_window(move |hex| hex.tools.resolve_adapter(java::DEBUGGER))?.map_err(|refusal| self.no_debugger(refusal))?;
                        return self.launch(slot, java::listening(adapter, port, options), what, Some(Waiting::Listens(runner)), cancel);
                    }
                    Ready::Waits { adapter, process, runner } => (adapter.to_owned(), LaunchOptions::new("", ""), what, Some(Waiting::Process(process, runner))),
                }
            }
            Target::Program(config) => {
                for part in config.parts() {
                    self.build_for_debugging(part, cancel)?;
                }
                let (name, given) = (config.name.clone(), asked.args.clone());
                let plan = self.host.in_window(move |hex| hex.tools.debug_plan_with(*config, given))?.map_err(|refusal| self.no_debugger(refusal))?;
                let mut launch = plan.launch;
                // The browser of the person's own session may still be open.
                launch.keep_page(rust_hex_data_dir(), "page of an agent")?;
                if let Some(input) = &asked.input {
                    if launch.adapter.id != crate::tools::hidl::HIDL_ADAPTER_ID {
                        return Err("Only the debugger of HIDL can type into a program. Give this one a file or arguments, or start it in your own shell.".to_owned());
                    }
                    launch.options.more.push(("input".to_owned(), Value::from(input.as_str())));
                }
                return self.launch(slot, launch, name, None, cancel);
            }
        };
        let spec = self.host.in_window(move |hex| hex.tools.resolve_adapter(&adapter))?.map_err(|refusal| self.no_debugger(refusal))?;
        self.launch(slot, DebugLaunchConfig { adapter: spec, options, terminate_on_stop: true, page: None, beside: Vec::new() }, what, waits, cancel)
    }

    /// Why there is no debugger. When Hex can get it, the person is asked whether it should.
    fn no_debugger(&self, refusal: LaunchRefusal) -> String {
        if let LaunchRefusal::AdapterMissing { id, .. } = &refusal {
            let id = id.clone();
            if self.host.in_window(move |hex| hex.debug_offers(&id, "An agent wants to debug here.")).unwrap_or(false) {
                return format!("{} The person sees a card in Hex that installs it with one click. Ask them, then start again.", refused(refusal));
            }
        }
        refused(refusal)
    }

    /// Builds what is debugged, if it is something that has to be built.
    fn build_for_debugging(&self, config: &LaunchConfiguration, cancel: &Cancel) -> Result<(), String> {
        if config.kind == ProjectKind::Java {
            let folder = config.working_directory.clone();
            let server = self.host.in_window(move |hex| hex.debug_java_server(&folder))?.map_err(|refusal| self.no_debugger(refusal))?;
            let prepared = java::prepare(&server, &java::Wanted::of(config, None), &|| cancel.is_stopped())?;
            let built = config.clone();
            return self.host.in_window(move |hex| hex.tools.note_prepared(&built, prepared));
        }
        let asked = config.clone();
        let call = self.host.in_window(move |hex| hex.tools.debug_build(&asked))?.map_err(refused)?;
        if let Some(call) = call {
            let step = Step { program: call.program, args: call.arguments, folder: config.working_directory.clone() };
            let ran = step.run(TO_BUILD, cancel)?;
            if ran.exit != 0 {
                let lines: Vec<&String> = ran.lines.iter().filter(|line| !line.trim().is_empty()).collect();
                let end: Vec<String> = lines[lines.len().saturating_sub(40)..].iter().map(|line| short(line, 300)).collect();
                return Err(format!("{} failed with {}, so nothing was started. `build` shows the errors in order.\n{}", step.shown(), ran.exit, end.join("\n")));
            }
        }
        if let Some(call) = crate::tools::launch::asks_where(config) {
            let step = Step { program: call.program, args: call.arguments, folder: config.working_directory.clone() };
            let said = step.run(TO_BUILD, cancel)?.lines.join("\n");
            let place = crate::tools::launch::said_where(config, &said).ok_or_else(|| format!("{} didn't say where the program is, so nothing was started.\n{}", step.shown(), short(&said, LONGEST_REASON)))?;
            let built = config.clone();
            self.host.in_window(move |hex| hex.tools.note_built(&built, place))?;
        }
        Ok(())
    }

    fn launch(&self, slot: &mut Slot, mut config: DebugLaunchConfig, what: String, waits: Option<Waiting>, cancel: &Cancel) -> Result<String, String> {
        if config.adapter.id == crate::tools::hidl::HIDL_ADAPTER_ID {
            config.options.kind = HIDL_KIND.to_owned();
        } else {
            config.options.kind.clone_from(&config.adapter.dap_kind);
        }
        let session = config.begin(config.options.just_my_code).map_err(|why| format!("{} didn't start: {why}", config.adapter.display_name))?;
        let mut debugged = Debugged::new(session, Whose::Program, what);
        debugged.start = waits.is_none().then(|| config.clone());
        debugged.page = Opener::new(config.page, config.beside.iter().map(|(name, _)| name.as_str()));
        let stops = placed(&slot.stops);
        let waited = waits.is_some();
        match waits {
            Some(Waiting::Process(process, runner)) => {
                let mut attach = AttachOptions::new(process);
                attach.kind.clone_from(&config.adapter.dap_kind);
                debugged.session.attach(attach, stops);
                debugged._runner = Some(runner);
            }
            Some(Waiting::Listens(runner)) => {
                debugged.session.launch(config.options, stops);
                debugged._runner = Some(runner);
            }
            None => debugged.session.launch(config.options, stops),
        }
        let mut hand = Hand { desk: self, debugged: &mut debugged, game: None, cancel };
        hand.until_begun()?;
        if waited {
            hand.until_stopped(0, FOR_A_STOP)?;
        } else {
            hand.until_stopped_or_quiet()?;
        }
        // A test host stops by itself once a debugger is there, in code that is nobody's.
        let folders = self.folders();
        let is_own = |stand: &Stand| stand.frames.iter().take(3).any(|frame| frame.file.as_deref().is_some_and(|file| folders.contain(Path::new(file))));
        if waited && hand.debugged.stand.is_stopped && !is_own(&hand.debugged.stand) {
            let before = hand.debugged.stand.stops;
            hand.debugged.session.continue_execution();
            hand.debugged.stand.is_stopped = false;
            hand.until_stopped(before, FOR_A_STOP)?;
        }
        let mut said = hand.told();
        if slot.stops.is_empty() && debugged.stand.ended.is_some() {
            said += "\nNo breakpoint was set, so it ran to its end. break sets one, then start again.";
        }
        slot.debugged = Some(debugged);
        Ok(said)
    }

    fn start_scene(&self, slot: &mut Slot, name: Option<&str>, test: Option<&str>, asked: &Asked, cancel: &Cancel) -> Result<String, String> {
        slot.debugged = None;
        self.start(slot, name, test, cancel)?;
        slot.debugged = Some(self.attach(slot, cancel)?);
        let Slot { played, stops, debugged, .. } = slot;
        let (Some(debugged), Some(game)) = (debugged.as_mut(), played.as_mut()) else { return Err("The game didn't start.".to_owned()) };
        if let Some(test) = test {
            debugged.what = format!("The test {test}");
        }
        let mut hand = Hand { desk: self, debugged, game: Some(game), cancel };
        if stops.is_empty() && test.is_none() && asked.ticks.is_none() {
            return Ok(format!("{} stands before its first tick, with the debugger in it. Set breakpoints with break, then continue.", hand.debugged.what));
        }
        hand.go_on(0, asked.ticks.unwrap_or(TICKS))?;
        Ok(hand.told())
    }
}

impl Hand<'_> {
    /// Waits until the program is going with its breakpoints in place.
    fn until_begun(&mut self) -> Result<(), String> {
        let end = Instant::now() + FOR_THE_START;
        loop {
            self.wait_a_little()?;
            match self.debugged.session.state() {
                DebugState::Starting if Instant::now() < end => {}
                DebugState::Starting => return Err("The debugger didn't get ready.".to_owned()),
                DebugState::Running | DebugState::Stopped => return Ok(()),
                // A short program may be over already, and that isn't a failure.
                DebugState::Ended => match self.debugged.session.failed() {
                    Some(why) => return Err(format!("The debugger can't start it: {}", short(&why, LONGEST_REASON))),
                    None => return Ok(()),
                },
            }
        }
    }
}

impl HexApp {
    /// Where the person's game stands under their debugger, if it is still that game.
    fn agent_stand(&mut self, process: u32) -> Option<Stand> {
        if self.engine_child_id() != Some(process) || !self.tools.debug.is_game() {
            return None;
        }
        let debug = &self.tools.debug;
        Some(Stand {
            stops: debug.stops_so_far(),
            reason: debug.stop_reason().to_owned(),
            frames: debug.frames().to_vec(),
            fault: debug.trap_text(),
            entity: debug.stopped_in().map(|entity| entity.name.clone()),
            is_stopped: debug.is_stopped(),
            ended: None,
        })
    }

    /// The person's own session with the game that they play, which begins if there is none. A program that they debug isn't
    /// disturbed.
    fn agent_enters_game(&mut self, process: u32) -> Result<Arc<DebugSession>, String> {
        if self.engine_child_id() != Some(process) {
            return Err("The person's game has ended.".to_owned());
        }
        if !self.tools.debug.is_game() {
            if self.tools.debug.is_debugging() {
                return Err("The person debugs a program of their own at the moment, and one debugger at a time is in the window.".to_owned());
            }
            let (input, output) = self.engine_debugger().ok_or("The person's game doesn't listen yet, it may still be starting.")?;
            self.tools.debug.attach_game(input, output);
        }
        self.tools.debug.session().ok_or_else(|| "The debugger didn't start.".to_owned())
    }

    /// The agent is done with the person's game. It goes on if it stands still, and whoever has breakpoints of their own keeps the
    /// debugger.
    fn agent_leaves_game(&mut self, process: u32) {
        if self.engine_child_id() == Some(process) && self.tools.debug.is_game() {
            if self.tools.debug.is_stopped() {
                self.tools.debug.continue_execution();
            }
            if self.tools.debug.script_stops() == 0 {
                self.tools.debug.detach();
            }
        }
    }

    fn agent_sets_stop(&mut self, path: &Path, stop: DebugBreakpoint) {
        let debug = &mut self.tools.debug;
        if debug.breakpoint_at(path, stop.line).is_none() {
            debug.toggle_breakpoint(path, stop.line);
        }
        debug.set_breakpoint_enabled(path, stop.line, true);
        debug.set_breakpoint_condition(path, stop.line, stop.condition);
        debug.set_breakpoint_log_message(path, stop.line, stop.log_message);
    }

    /// Everything that can be debugged here.
    fn agent_launches(&mut self) -> Vec<LaunchConfiguration> {
        self.tools_refresh_launch_summary();
        self.tools.launch_configurations(self.tools_state.project_summary.as_ref(), None)
    }

    /// What F5 would start, with this file on the screen if there is one.
    fn agent_launch(&mut self, file: Option<&Path>) -> Result<LaunchConfiguration, LaunchRefusal> {
        self.tools_refresh_launch_summary();
        self.tools.launch_for(self.tools_state.project_summary.as_ref(), file)
    }
}
