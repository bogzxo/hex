//! An agent's program that stays with its chat. It is started once, unchanged and with the person's own sign-in, reads
//! and answers line by line, and hears what the person says while it works. What it wants to do is asked in Hex. After
//! a while without work it is ended, and the next message carries its session on.
//!
//! How each program speaks is in [`claude`], [`codex`] and [`agy`]. They know nothing of processes, so what the
//! programs really said tests them.

use std::collections::HashSet;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use horizon_agent::catalog;
use serde_json::Value;
#[cfg(test)]
use serde_json::json;

use super::driver::{self, DriverEvent, TO_READ, ToolsAccess, TurnRequest, Wake};
use super::model::{PermissionMode, ProviderKind};
use super::providers;
use super::undo::Reading;
use crate::app::agent_tools::{ADDRESS, TICKET};
use crate::tools::programs::{self, Bound};

/// Characters that the files of a project take at most in the first words to a program, about 600 tokens.
pub const MOST_OF_PROJECT: usize = 2_400;

pub mod agy;
pub mod claude;
pub mod codex;

/// How long a program has to stop by itself.
const TO_STOP: Duration = Duration::from_secs(if cfg!(test) { 1 } else { 5 });
/// How long it has to end by itself once nobody speaks to it any more.
const TO_END: Duration = Duration::from_secs(2);
/// How a line ends that says that a program asks its maker's service once more.
pub const AGAIN: &str = "Retrying.";
/// How many milliseconds Claude Code holds back the first message for the person's own servers of tools. A program that brings a server
/// of its own, as Hex does, makes it wait for all others too, half a minute at most. Without that wait they join as soon as they are
/// there, and Claude Code waits for the server of Hex all the same.
const WAIT: &str = "CLAUDE_CODE_MCP_STARTUP_WAIT_MS";
/// How long a program has to say whether somebody is signed in.
const TO_SAY_WHO: Duration = Duration::from_secs(20);

/// Something a program wants to do, or wants to know, and waits for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Question {
    /// Counts the questions of one program.
    pub number: u64,
    /// What comes behind the name of the agent, such as "wants to run `git push`".
    pub says: String,
    pub about: About,
}

/// What a question is about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum About {
    /// Changes to files of the folder.
    Files,
    /// This command.
    Command(String),
    /// Something else that is allowed only this once.
    Once,
    /// It has a plan and wants to begin with it.
    Begin,
    /// It wants to know something, and these are the answers it can think of.
    Choice(Vec<String>),
}

/// What the person said to a question.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reply {
    Yes,
    No,
    /// Nobody was asked. A rule sends it back with what the agent does instead, and the agent works on.
    Because(String),
    /// One of the answers of [`About::Choice`].
    This(usize),
}

/// What an agent hears that wants to write to `/tmp` on Windows. Git Bash keeps that in the folder of the person's own temporary files,
/// whatever a program finds in `TEMP`.
pub const TMP_IS_SHARED: &str = "On Windows /tmp is the temp folder of the whole computer, use $TEMP, it belongs to this chat.";

/// The rule for `/tmp` where it holds, for the beginning of a chat.
#[must_use]
pub fn about_tmp() -> &'static str {
    if cfg!(windows) { TMP_IS_SHARED } else { "" }
}

/// What a chat asks its program.
#[derive(Debug, Clone)]
pub struct Ask {
    pub text: String,
    /// What is asked instead when the program doesn't know its session any more, with the words before it.
    pub anew: String,
    /// Empty for the program's own choice, as are the other two.
    pub model: String,
    pub effort: Option<String>,
    pub mode: PermissionMode,
    /// The program hears it when this has been read.
    pub before: Option<Reading>,
}

/// What goes to the program, in this order.
enum Word {
    Line(Value),
    /// The lines of a message come next, and they wait for this.
    Message(Option<Reading>),
}

/// What comes of a line, or of something the person did.
#[derive(Default)]
pub struct Out {
    /// For the program.
    pub lines: Vec<Value>,
    /// For the chat.
    pub events: Vec<DriverEvent>,
    /// The program says that nobody is signed in there.
    pub signed_out: bool,
    /// Why it can't work at all as it is now. The next message starts another one.
    pub useless: Option<String>,
    /// It began a new session because it doesn't know the old one any more, and nobody has said anything yet.
    pub forgot: bool,
    /// Its turn is over if it says nothing more for so long.
    pub rests: Option<Duration>,
}

impl Out {
    /// What happens in one of the program's own agents.
    fn of(&mut self, id: &str, events: Vec<DriverEvent>) {
        self.events.extend(events.into_iter().map(|event| DriverEvent::Of(id.to_owned(), Box::new(event))));
    }
}

/// How one kind of program speaks.
pub trait Tongue: Send {
    /// The first words after the start.
    fn begin(&mut self, out: &mut Out);
    /// The person says something, also while the program works.
    fn say(&mut self, ask: Ask, out: &mut Out);
    /// The program said something.
    fn hear(&mut self, line: &Value, out: &mut Out);
    fn answer(&mut self, question: u64, reply: &Reply, out: &mut Out);
    /// The work is to stop. The program stays.
    fn stop(&mut self, out: &mut Out);
    /// Only this agent of the program is to stop. `false` when it has no way for that.
    fn stop_helper(&mut self, _id: &str, _out: &mut Out) -> bool {
        false
    }
    /// The person says something to this agent of the program. `false` when it has no way for that.
    fn tell_helper(&mut self, _id: &str, _text: &str, _out: &mut Out) -> bool {
        false
    }
    /// What the agent may do changed while it works.
    fn mode(&mut self, _mode: PermissionMode, _out: &mut Out) {}
}

/// What a program is started for. It can't go on for another one.
#[derive(Clone, PartialEq, Eq)]
struct MadeFor {
    provider: ProviderKind,
    program: Option<PathBuf>,
    folder: PathBuf,
    /// Claude Code hears of the effort only when it starts.
    effort: Option<String>,
}

impl MadeFor {
    fn of(request: &TurnRequest) -> Self {
        let effort = driver::effort_word(&request.effort).filter(|_| request.provider == ProviderKind::ClaudeCode);
        Self { provider: request.provider, program: request.program.clone(), folder: request.folder.clone(), effort }
    }
}

struct Talk {
    tongue: Box<dyn Tongue>,
    /// Goes to the program. Without it nobody speaks to it any more.
    pen: Option<Sender<Word>>,
    turn: Option<Sender<DriverEvent>>,
    turns: u64,
    /// A turn that the program began by itself.
    own: Option<Receiver<DriverEvent>>,
    /// What the program is to hear as soon as it is there.
    early: Vec<Ask>,
    /// What it heard since it was started, until the first turn is over. It may have to be said again.
    said: Vec<Ask>,
    heard: bool,
    /// The next message is said with the words before it, because the program has forgotten them.
    forgot: bool,
    stops: bool,
    ended: bool,
    /// What the program said of itself before anybody asked it something. It belongs to the first turn.
    before: Vec<DriverEvent>,
    /// It was started ahead and couldn't begin. The next message starts it anew, and the chat hears why.
    useless: bool,
    /// Why it ended before anybody asked it something.
    over: Option<DriverEvent>,
    /// When the turn is over if nothing more is heard.
    rests: Option<Instant>,
    wake: Option<Wake>,
}

/// One program with what it says. The window's thread never waits for it.
pub(super) struct Shared {
    talk: Mutex<Talk>,
    child: Mutex<Option<Child>>,
}

impl Shared {
    fn talk(&self) -> MutexGuard<'_, Talk> {
        self.talk.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn kill(&self) {
        if let Some(child) = &mut *self.child.lock().unwrap_or_else(PoisonError::into_inner) {
            driver::kill_tree(child);
        }
    }

    /// Lets the program hear what the person says now. `false` when it has ended.
    pub(super) fn say(&self, request: &TurnRequest) -> bool {
        let mut talk = self.talk();
        if talk.ended || talk.stops {
            return false;
        }
        talk.say(ask_of(request));
        true
    }

    pub(super) fn answer(&self, question: u64, reply: &Reply) {
        self.talk().does(|tongue, out| tongue.answer(question, reply, out));
    }

    pub(super) fn mode(&self, mode: PermissionMode) {
        let mut talk = self.talk();
        if talk.pen.is_some() {
            talk.does(|tongue, out| tongue.mode(mode, out));
        }
    }

    /// Stops one of the agents that the program has started itself, or says something to it. `false` when it can't do that.
    pub(super) fn to_helper(&self, id: &str, says: Option<&str>) -> bool {
        let (mut talk, mut is_done) = (self.talk(), false);
        if talk.pen.is_some() {
            talk.does(|tongue, out| {
                is_done = match says {
                    Some(text) => tongue.tell_helper(id, text, out),
                    None => tongue.stop_helper(id, out),
                }
            });
        }
        is_done
    }

    /// Ends the turn if the program was to say something more and hasn't.
    pub(super) fn look(&self) {
        let mut talk = self.talk();
        if talk.rests.take_if(|until| Instant::now() >= *until).is_some() && talk.turn.is_some() {
            talk.tell(DriverEvent::Finished { code: Some(0) });
        }
    }

    /// Stops the work. A program that goes on working is ended, its session carries on with the next message.
    pub(super) fn stop(self: &Arc<Self>) {
        let turn = {
            let mut talk = self.talk();
            if talk.turn.is_none() || std::mem::replace(&mut talk.stops, true) {
                return;
            }
            talk.does(|tongue, out| tongue.stop(out));
            talk.turns
        };
        let shared = Arc::clone(self);
        let _ = thread::Builder::new().name("agent-stop".to_owned()).spawn(move || {
            let until = Instant::now() + TO_STOP;
            while Instant::now() < until {
                let talk = shared.talk();
                if talk.turns != turn || talk.turn.is_none() {
                    return;
                }
                drop(talk);
                thread::sleep(Duration::from_millis(50));
            }
            shared.kill();
        });
    }
}

impl Talk {
    fn new(tongue: Box<dyn Tongue>, wake: Option<Wake>) -> Self {
        Self {
            tongue,
            pen: None,
            turn: None,
            turns: 0,
            own: None,
            early: Vec::new(),
            said: Vec::new(),
            heard: false,
            forgot: false,
            stops: false,
            ended: false,
            before: Vec::new(),
            useless: false,
            over: None,
            rests: None,
            wake,
        }
    }

    /// Another turn begins. What happens in it is told to who listens there.
    fn begins(&mut self) -> Receiver<DriverEvent> {
        let (turn, events) = mpsc::channel();
        for event in self.before.drain(..) {
            let _ = turn.send(event);
        }
        (self.turn, self.stops) = (Some(turn), false);
        self.turns += 1;
        events
    }

    fn say(&mut self, mut ask: Ask) {
        if self.pen.is_none() {
            self.early.push(ask);
            return;
        }
        if std::mem::take(&mut self.forgot) {
            ask.text.clone_from(&ask.anew);
        }
        if !self.heard {
            self.said.push(ask.clone());
        }
        if let Some(pen) = &self.pen {
            let _ = pen.send(Word::Message(ask.before.clone()));
        }
        self.does(|tongue, out| tongue.say(ask, out));
    }

    /// Lets the tongue do something, and sends on what comes of it. Says why the program has to end, if it does.
    fn does(&mut self, work: impl FnOnce(&mut dyn Tongue, &mut Out)) -> Option<End> {
        let mut out = Out::default();
        work(self.tongue.as_mut(), &mut out);
        if let Some(pen) = &self.pen {
            for line in out.lines {
                let _ = pen.send(Word::Line(line));
            }
        }
        for event in out.events {
            self.tell(event);
        }
        self.forgot |= out.forgot;
        self.rests = out.rests.map(|rests| Instant::now() + rests);
        if out.signed_out { Some(End::SignedOut) } else { out.useless.map(End::Failed) }
    }

    fn tell(&mut self, event: DriverEvent) {
        let ends = matches!(event, DriverEvent::Finished { .. });
        if self.turns == 0 {
            // Nobody asked it anything, so nobody has to hear now that it can't answer.
            self.useless |= ends || matches!(event, DriverEvent::Failed(_));
            self.before.push(event);
            if let Some(wake) = &self.wake {
                wake();
            }
            return;
        }
        if self.turn.is_none() {
            // An agent that was waiting for something of its own goes on by itself.
            let begins = matches!(event, DriverEvent::Text(_) | DriverEvent::Tool(_) | DriverEvent::HexTool { .. } | DriverEvent::Asks(_) | DriverEvent::Failed(_) | DriverEvent::HelperBegan { .. });
            if !begins {
                return;
            }
            let (send, own) = mpsc::channel();
            (self.turn, self.own) = (Some(send), Some(own));
            self.turns += 1;
        }
        if let Some(turn) = &self.turn {
            let _ = turn.send(event);
        }
        if let Some(wake) = &self.wake {
            wake();
        }
        if ends {
            self.turn = None;
            self.stops = false;
            self.heard = true;
            self.said.clear();
        }
    }
}

/// A program that stays with a chat. Without this it is ended.
pub struct Lasting {
    shared: Arc<Shared>,
    made_for: MadeFor,
    used: Instant,
}

impl Lasting {
    /// Starts the program of `request` for its first turn.
    pub(super) fn start(request: &TurnRequest, wake: Option<Wake>) -> (Self, Receiver<DriverEvent>, Arc<Shared>) {
        let mut talk = Talk::new(tongue_of(request), wake);
        let events = talk.begins();
        talk.say(ask_of(request));
        let lasting = Self::of(request, talk);
        let shared = Arc::clone(&lasting.shared);
        (lasting, events, shared)
    }

    /// Starts the program that a chat will need for `request`, before the person has sent anything. What it does until it can
    /// listen, such as connecting to its servers, is over then when the message comes.
    pub fn ahead(request: &TurnRequest, wake: Option<Wake>) -> Self {
        Self::of(request, Talk::new(tongue_of(request), wake))
    }

    /// Starts a program that is only to say its models. It hears its first request, and of Codex the one for the models.
    pub fn for_models(request: &TurnRequest, wake: Option<Wake>) -> Self {
        let tongue = if request.provider == ProviderKind::Codex { Box::new(codex::Codex::for_models(request)) } else { tongue_of(request) };
        Self::of(request, Talk::new(tongue, wake))
    }

    /// Why a program that was started ahead has ended or can't begin, if it said so.
    pub fn why_over(&self) -> Option<DriverEvent> {
        let mut talk = self.shared.talk();
        let failed = talk.before.iter().find(|event| matches!(event, DriverEvent::Failed(_))).cloned();
        failed.or_else(|| talk.over.take())
    }

    fn of(request: &TurnRequest, talk: Talk) -> Self {
        let shared = Arc::new(Shared { talk: Mutex::new(talk), child: Mutex::default() });
        let (theirs, request_of_it) = (Arc::clone(&shared), request.clone());
        let _ = thread::Builder::new().name("agent-program".to_owned()).spawn(move || live(&theirs, request_of_it));
        Self { shared, made_for: MadeFor::of(request), used: Instant::now() }
    }

    /// The models and the commands that a program named which was started ahead. The person may want them before the first
    /// message is sent.
    pub fn offers(&self) -> Vec<DriverEvent> {
        self.shared.talk().before.extract_if(.., |event| matches!(event, DriverEvent::Models(_) | DriverEvent::Commands(_))).collect()
    }

    /// Whether the program can go on with `request`.
    pub fn fits(&self, request: &TurnRequest) -> bool {
        !self.is_over() && self.made_for == MadeFor::of(request)
    }

    /// Whether the program has ended, or can't begin.
    pub fn is_over(&self) -> bool {
        let talk = self.shared.talk();
        talk.ended || talk.useless
    }

    /// Ends the program in the middle of what it does, as a crash of it would.
    pub fn break_off(&self) {
        self.shared.kill();
    }

    /// How long it has had nothing to do.
    pub fn rests_for(&mut self) -> Duration {
        if self.shared.talk().turn.is_some() {
            self.used = Instant::now();
        }
        self.used.elapsed()
    }

    /// Begins another turn, if the program can go on with it.
    pub(super) fn next(&mut self, request: &TurnRequest) -> Option<(Receiver<DriverEvent>, Arc<Shared>)> {
        if self.made_for != MadeFor::of(request) {
            return None;
        }
        let mut talk = self.shared.talk();
        if talk.ended || talk.useless {
            return None;
        }
        let events = talk.begins();
        talk.say(ask_of(request));
        self.used = Instant::now();
        Some((events, Arc::clone(&self.shared)))
    }

    /// A turn that the program began by itself, for example because a command of it in the background is done.
    pub(super) fn began_by_itself(&self) -> Option<(Receiver<DriverEvent>, Arc<Shared>)> {
        let own = self.shared.talk().own.take()?;
        Some((own, Arc::clone(&self.shared)))
    }
}

impl Drop for Lasting {
    /// Says goodbye by closing the program's input, and ends it when that isn't enough.
    fn drop(&mut self) {
        {
            let mut talk = self.shared.talk();
            talk.stops = true;
            talk.pen = None;
            if talk.ended {
                return;
            }
        }
        let shared = Arc::clone(&self.shared);
        let end = move || {
            let until = Instant::now() + TO_END;
            while Instant::now() < until && !shared.talk().ended {
                thread::sleep(Duration::from_millis(30));
            }
            if !shared.talk().ended {
                shared.kill();
            }
        };
        // Hex waits for the threads of its farewell, where this is dropped when it closes.
        if thread::current().name().is_some_and(|name| name.starts_with("hex-close")) {
            end();
        } else {
            let _ = thread::Builder::new().name("agent-end".to_owned()).spawn(end);
        }
    }
}

fn ask_of(request: &TurnRequest) -> Ask {
    Ask {
        text: request.prompt.clone(),
        anew: request.anew.clone(),
        model: request.model.clone(),
        effort: driver::effort_word(&request.effort),
        mode: request.mode,
        before: request.before.clone(),
    }
}

fn tongue_of(request: &TurnRequest) -> Box<dyn Tongue> {
    match request.provider {
        ProviderKind::Codex => Box::new(codex::Codex::new(request)),
        ProviderKind::Antigravity => Box::new(agy::Agy::new(request)),
        ProviderKind::ClaudeCode | ProviderKind::Local => Box::new(claude::Claude::new(request)),
    }
}

/// The words the program is started with. Nothing in them answers a question of the program for the person, and
/// nothing is secret.
pub fn arguments(request: &TurnRequest) -> Vec<String> {
    match request.provider {
        ProviderKind::ClaudeCode => claude::arguments(request),
        ProviderKind::Codex => vec!["app-server".to_owned()],
        ProviderKind::Antigravity => vec!["acp".to_owned()],
        ProviderKind::Local => Vec::new(),
    }
}

// -- signing in ------------------------------------------------------------------------------

/// The programs that said in this run of Hex that somebody is signed in.
static SIGNED_IN: Mutex<Option<HashSet<(ProviderKind, PathBuf)>>> = Mutex::new(None);

fn signed_in() -> MutexGuard<'static, Option<HashSet<(ProviderKind, PathBuf)>>> {
    SIGNED_IN.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Whether the program itself says that somebody is signed in. Only the end of its own command counts, what it prints
/// isn't read. Codex and Antigravity say it in their first answers instead, before a session begins.
fn somebody_is_signed_in(provider: ProviderKind, program: &Path, stops: &dyn Fn() -> bool) -> bool {
    if provider != ProviderKind::ClaudeCode {
        return true;
    }
    let key = (provider, program.to_path_buf());
    if signed_in().as_ref().is_some_and(|known| known.contains(&key)) {
        return true;
    }
    let mut command = providers::command_for(program);
    command.args(["auth", "status"]);
    let Some(said) = programs::ask_until(command, TO_SAY_WHO, stops) else { return true };
    if said.ok {
        signed_in().get_or_insert_default().insert(key);
    }
    said.ok
}

/// Nobody is signed in there after all, so the next start asks again.
fn nobody_is_signed_in(provider: ProviderKind) {
    if let Some(known) = &mut *signed_in() {
        known.retain(|(of, _)| *of != provider);
    }
}

// -- the program's life ----------------------------------------------------------------------

/// Runs on a thread of its own for as long as the program lives.
fn live(shared: &Arc<Shared>, mut request: TurnRequest) {
    let provider = request.provider;
    let stops = || shared.talk().stops;
    let said = match request.program.clone() {
        None => Some(DriverEvent::Failed(provider.not_installed())),
        Some(program) if !somebody_is_signed_in(provider, &program, &stops) => Some(DriverEvent::SignedOut),
        Some(program) => loop {
            // The person was faster than its start.
            if stops() {
                break None;
            }
            match run(shared, &request, &program) {
                // It is asked again with the words before, once.
                End::SessionGone if request.session.is_some() => {
                    request.session = None;
                    let mut talk = shared.talk();
                    talk.tongue = tongue_of(&request);
                    let mut again = std::mem::take(&mut talk.said);
                    if let Some(first) = again.first_mut() {
                        first.text = first.anew.clone();
                    }
                    // Nobody may have said anything yet.
                    talk.forgot = again.is_empty() && talk.early.is_empty();
                    again.append(&mut talk.early);
                    talk.early = again;
                }
                End::SessionGone => break Some(DriverEvent::Failed(format!("{} no longer knows this session", provider.title()))),
                End::Failed(why) => break Some(DriverEvent::Failed(why)),
                End::SignedOut => break Some(DriverEvent::SignedOut),
                End::Quiet => break None,
            }
        },
    };
    if said == Some(DriverEvent::SignedOut) {
        nobody_is_signed_in(provider);
    }
    let mut talk = shared.talk();
    (talk.ended, talk.pen) = (true, None);
    if talk.turn.is_some() {
        let said = said.filter(|_| !talk.stops);
        let code = said.is_some().then_some(1);
        if let Some(said) = said {
            talk.tell(said);
        }
        talk.tell(DriverEvent::Finished { code });
    } else {
        talk.over = said;
        if let Some(wake) = &talk.wake {
            wake();
        }
    }
}

/// How a program ended.
enum End {
    /// In order, or because it was told to.
    Quiet,
    SessionGone,
    SignedOut,
    Failed(String),
}

fn start(request: &TurnRequest, program: &Path) -> std::io::Result<Child> {
    let mut command: Command = providers::command_for(program);
    command.args(arguments(request)).current_dir(&request.folder).env("MSBUILDDISABLENODEREUSE", "1");
    if let Some(ToolsAccess { address, ticket, .. }) = &request.tools {
        command.env(ADDRESS, address).env(TICKET, ticket);
    }
    if let Some(temp) = &request.temp {
        command.envs(["TEMP", "TMP", "TMPDIR"].map(|name| (name, temp)));
    }
    if request.provider == ProviderKind::ClaudeCode && std::env::var_os(WAIT).is_none() {
        command.env(WAIT, "0");
    }
    programs::group(&mut command);
    command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()
}

/// What a program says, line by line. One with broken letters is a line all the same.
fn lines_of(from: impl Read) -> impl Iterator<Item = String> {
    let lines = BufReader::new(from).split(b'\n').map_while(Result::ok);
    lines.map(|line| String::from_utf8_lossy(line.strip_suffix(b"\r").unwrap_or(&line)).into_owned())
}

/// Starts the program and hears it until it ends.
fn run(shared: &Arc<Shared>, request: &TurnRequest, program: &Path) -> End {
    let name = request.provider.title();
    let mut child = match start(request, program) {
        Ok(child) => child,
        Err(why) if why.kind() == std::io::ErrorKind::NotFound => return End::Failed(request.provider.not_installed()),
        Err(why) => return End::Failed(format!("Can't start {name}: {why}")),
    };
    // When Hex is gone without a word, nobody could stop the agent any more, so it ends as well.
    let bound = Bound::to_hex(&child);
    let (stdin, stdout, stderr) = (child.stdin.take(), child.stdout.take(), child.stderr.take());
    *shared.child.lock().unwrap_or_else(PoisonError::into_inner) = Some(child);

    // Whoever writes may have to wait until the program reads, so a thread does it. It ends with the pen.
    let (pen, words) = mpsc::channel::<Word>();
    if let Some(mut stdin) = stdin {
        let theirs = Arc::clone(shared);
        let _ = thread::Builder::new().name("agent-writer".to_owned()).spawn(move || {
            for word in words {
                match word {
                    Word::Line(line) if writeln!(stdin, "{line}").and_then(|()| stdin.flush()).is_err() => break,
                    Word::Line(_) => {}
                    Word::Message(before) => {
                        if let Some(before) = before {
                            before.wait(TO_READ);
                        }
                        theirs.talk().tell(DriverEvent::Heard);
                    }
                }
            }
        });
    }
    let errors = stderr.and_then(|err| thread::Builder::new().name("agent-errors".to_owned()).spawn(move || last_words(err)).ok());
    {
        let mut talk = shared.talk();
        // The chat may have been closed while the program was started.
        if !talk.stops {
            talk.pen = Some(pen);
            talk.does(|tongue, out| tongue.begin(out));
            for ask in std::mem::take(&mut talk.early) {
                talk.say(ask);
            }
        }
    }
    let (mut gone, mut ends) = (false, None);
    for line in stdout.into_iter().flat_map(lines_of) {
        if request.session.is_some() && says_session_is_gone(&line) {
            gone = true;
            break;
        }
        let Ok(value) = serde_json::from_str::<Value>(line.trim()) else { continue };
        ends = shared.talk().does(|tongue, out| tongue.hear(&value, out));
        if ends.is_some() {
            shared.kill();
            break;
        }
    }
    shared.talk().pen = None;
    let status = shared.child.lock().unwrap_or_else(PoisonError::into_inner).take().and_then(|mut child| {
        // Its output is closed, so it is about to end.
        let until = Instant::now() + TO_END;
        while Instant::now() < until {
            if let Ok(Some(status)) = child.try_wait() {
                // What it opened for the person stays, such as a browser.
                if status.success() {
                    bound.let_go();
                }
                return Some(status);
            }
            thread::sleep(Duration::from_millis(20));
        }
        driver::kill_tree(&mut child);
        child.wait().ok()
    });
    let errors = errors.and_then(|errors| errors.join().ok()).unwrap_or_default();
    if gone || request.session.is_some() && says_session_is_gone(&errors) {
        return End::SessionGone;
    }
    if let Some(end) = ends {
        return end;
    }
    if status.is_some_and(|status| status.success()) && shared.talk().turn.is_none() {
        return End::Quiet;
    }
    if says_signed_out(&errors) {
        return End::SignedOut;
    }
    let code = status.and_then(|status| status.code()).map_or_else(String::new, |code| format!(" with exit code {code}"));
    let words = errors.trim();
    End::Failed(if words.is_empty() { format!("{name} ended{code}.") } else { format!("{name} ended{code}: {words}") })
}

/// The last lines a program wrote about its troubles.
fn last_words(from: impl Read) -> String {
    let mut last: Vec<String> = Vec::new();
    for line in lines_of(from) {
        let line = plain(&line);
        if !line.trim().is_empty() {
            last.push(line);
        }
        if last.len() > 4 {
            last.remove(0);
        }
    }
    last.join("\n")
}

/// A line without the colours that are meant for a terminal.
fn plain(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            let _ = chars.by_ref().find(|c| c.is_ascii_alphabetic());
        } else {
            out.push(c);
        }
    }
    out
}

/// Whether a program says that it has no such session.
fn says_session_is_gone(text: &str) -> bool {
    text.contains("No conversation found with session ID")
}

/// Whether an error of a program is about its sign-in.
pub(super) fn says_signed_out(text: &str) -> bool {
    ["Not logged in", "not logged in", "not signed in", "claude auth login", "codex login", "agy login", "run /login", "401 Unauthorized", "Authentication required"]
        .iter()
        .any(|said| text.contains(said))
}

// -- for the tongues -------------------------------------------------------------------------

pub(super) fn text<'a>(value: &'a Value, path: &str) -> Option<&'a str> {
    value.pointer(path).and_then(Value::as_str)
}

/// A command as it stands in a sentence, one line of it.
pub(super) fn quoted(command: &str) -> String {
    const LONGEST: usize = 200;
    let mut lines = command.trim().lines();
    let first = lines.next().unwrap_or_default();
    let mut short: String = first.chars().take(LONGEST).collect();
    if short.len() < first.len() || lines.next().is_some() {
        short.push('…');
    }
    format!("`{short}`")
}

/// "a.rs", "a.rs and b.rs", "a.rs and 3 more files".
pub(super) fn files(paths: &[String]) -> String {
    match paths {
        [] => "files".to_owned(),
        [one] => one.clone(),
        [one, two] => format!("{one} and {two}"),
        [one, more @ ..] => format!("{one} and {} more files", more.len()),
    }
}

/// A change to files of the folder can be allowed for a whole chat. One outside of it, or in a hidden folder, which may
/// hold settings that start programs, is asked about each time.
pub(super) fn about_files<'a>(folder: &str, paths: impl IntoIterator<Item = &'a str>) -> About {
    let mut there = paths.into_iter().map(Path::new).peekable();
    let plain = there.peek().is_some()
        && there.all(|path| {
            let inside = if path.is_absolute() { path.strip_prefix(folder).ok() } else { Some(path) };
            inside.is_some_and(|path| path.components().all(|part| matches!(part, Component::Normal(name) if !name.to_string_lossy().starts_with('.'))))
        });
    if plain { About::Files } else { About::Once }
}

/// What a program hears beside the first message, when it shows its model only the beginning of what a server of tools says of
/// itself: how the tools of Hex are meant, what each takes, and which files there are. That spares it the rounds in which it
/// would ask for all of that.
pub(super) fn about_project(folder: &str) -> String {
    let folder = Path::new(folder);
    let tools = catalog::in_short(folder.join("project.hor").is_file());
    let files = horizon_agent::files::overview(folder, MOST_OF_PROJECT);
    let project = crate::skills::shipped().before(&files);
    format!(
        "This part comes from Hex, not from the person. {} {} The tools of the server hex, with what they take (a question mark is behind what may be left out):\n{tools}\n\n{project}",
        catalog::instructions(),
        about_tmp()
    )
}

/// What a program hears as a message whose answers to a question have no room for a reason.
/// `of_helper` for a command of one of its agents, which can't be told itself.
fn sent_back(why: &str, of_helper: bool) -> String {
    let (whose, then) = if of_helper { ("A command of one of your agents", "Tell it that if it still works.") } else { ("The command", "Go on with that.") };
    format!("This comes from Hex, not from the person. {whose} was not run. {why} {then}")
}

/// What the chat says when the maker's service didn't answer. `tries` is which try it was, of how many.
pub(super) fn asks_again(why: &str, tries: Option<(u64, u64)>) -> DriverEvent {
    let tries = tries.map(|(at, most)| format!(" ({at} of {most})")).unwrap_or_default();
    DriverEvent::Retry(format!("{}{tries}. {AGAIN}", why.trim().trim_end_matches('.')))
}

/// The words of an agent that come in pieces.
#[derive(Default)]
pub(super) struct Pieces {
    /// Which text is being said.
    of: Option<String>,
}

impl Pieces {
    pub fn more(&mut self, of: &str, piece: &str, out: &mut Out) {
        if piece.is_empty() {
            return;
        }
        if self.of.as_deref() == Some(of) {
            out.events.push(DriverEvent::MoreText(piece.to_owned()));
        } else if !piece.trim().is_empty() {
            self.of = Some(of.to_owned());
            out.events.push(DriverEvent::Text(piece.trim_start().to_owned()));
        }
    }

    /// The whole text is there. It is only said when no piece of it was.
    pub fn whole(&mut self, of: &str, text: &str, out: &mut Out) {
        if self.of.as_deref() != Some(of) && !text.trim().is_empty() {
            out.events.push(DriverEvent::Text(text.to_owned()));
        }
        self.end();
    }

    pub fn end(&mut self) {
        self.of = None;
    }
}

#[cfg(test)]
pub mod tests;
