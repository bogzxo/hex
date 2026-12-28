//! Where calls arrive. All of this runs on threads of the calls, never on the window's.

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use horizon_agent::link::{Answers, Hello};
use horizon_agent::{Answer, Cancel, Code, Does, Files, Folders, Gate, Mode, Tool, Verdict, catalog, code};
use serde_json::{Map, Value};

use super::desk::Desk;
use super::docs::docs;
use super::play::Games;
use super::touched::Touched;
use super::{Said, Show};
use crate::agentic::lasting::{MOST_OF_PROJECT, about_tmp};
use crate::agentic::steps::{self, Step};
use crate::app::HexApp;
use crate::engine::asked::Measuring;

/// Something that the window's thread does for a call.
pub(super) type Job = Box<dyn FnOnce(&mut HexApp) + Send>;
type Wake = Arc<dyn Fn() + Send + Sync>;

/// How long the window may be busy before a call gives up.
const FOR_THE_WINDOW: Duration = Duration::from_secs(20);

/// The tools that run here. A program is only offered these.
const TOOLS: [&str; 30] = [
    "problems",
    "symbol",
    "find_symbols",
    "outline",
    "read_file",
    "search",
    "edit_file",
    "rename",
    "quick_fix",
    "run_tests",
    "build",
    "history",
    "docs",
    "show",
    "scene_read",
    "scene_measure",
    "scene_edit",
    "terrain",
    "assets",
    "screenshot",
    "film",
    "play",
    "send_input",
    "debug",
    "time_travel",
    "evaluate",
    "log",
    "crash",
    "measure",
    "agents",
];

const OUTSIDE: &str = "A program that Hex didn't start only reads here. Start a chat in Hex to change something.";

/// What the window says about itself, so that not every question has to go there.
#[derive(Default)]
struct Open {
    folders: Folders,
    roots: Vec<PathBuf>,
    game: bool,
    /// Which chat a ticket belongs to.
    tickets: HashMap<String, u64>,
    gates: HashMap<u64, Gate>,
    /// The chats that an agent works for, whose person has allowed something for all that belongs to them.
    above: HashMap<u64, Vec<u64>>,
    /// The tools for code of each chat, which remember what they offered it.
    codes: HashMap<Option<u64>, Arc<Code>>,
}

impl Open {
    /// Whether the person has allowed this in one of the chats that `agent` works for.
    fn was_allowed_above(&self, agent: u64, tool: &Tool, does: Does) -> bool {
        self.above.get(&agent).into_iter().flatten().filter_map(|chat| self.gates.get(chat)).any(|gate| gate.was_allowed(tool, does))
    }
}

/// Who wants something of the window: the chat whose program calls, and the number of the call. Which agent in that program it was
/// may turn out only later.
#[derive(Debug, Clone, Copy, Default)]
pub(in crate::app) struct Caller {
    pub(in crate::app) chat: Option<u64>,
    pub(in crate::app) call: u64,
}

thread_local! {
    /// The number of the call that this thread works for. Each has a thread of its own.
    static CALL: Cell<u64> = const { Cell::new(0) };
}

/// The call that is being worked on here.
pub(super) fn caller(chat: Option<u64>) -> Caller {
    Caller { chat, call: CALL.get() }
}

/// The tools of one window.
pub(super) struct Host {
    jobs: Sender<Job>,
    wake: Mutex<Option<Wake>>,
    open: Mutex<Open>,
    files: Arc<Files>,
    /// What measures places of scenes.
    pub(super) measuring: Measuring,
    /// The games that agents play.
    pub(super) games: Games,
    calls: AtomicUsize,
    /// Which chat has seen and changed which file.
    touched: Mutex<Touched>,
    /// What the calls of the chats do, for their rows there.
    steps: Mutex<Vec<(u64, Step)>>,
    me: std::sync::Weak<Host>,
}

impl Host {
    pub(super) fn new() -> (Arc<Self>, Receiver<Job>) {
        let (jobs, received) = mpsc::channel();
        let host = Arc::new_cyclic(|me| Self {
            jobs,
            wake: Mutex::default(),
            open: Mutex::default(),
            files: Arc::default(),
            measuring: Measuring::default(),
            games: Games::default(),
            calls: AtomicUsize::new(0),
            touched: Mutex::default(),
            steps: Mutex::default(),
            me: me.clone(),
        });
        (host, received)
    }

    fn open(&self) -> MutexGuard<'_, Open> {
        self.open.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(super) fn touched(&self) -> MutexGuard<'_, Touched> {
        self.touched.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// How the window is woken for a job.
    pub(super) fn wake_with(&self, wake: Option<Wake>) {
        let mut held = self.wake.lock().unwrap_or_else(PoisonError::into_inner);
        if held.is_none() {
            *held = wake;
        }
    }

    /// Lets the window have a frame soon.
    pub(super) fn wake(&self) {
        if let Some(wake) = &*self.wake.lock().unwrap_or_else(PoisonError::into_inner) {
            wake();
        }
    }

    /// What is open in the window, what each chat may do now, and for which chats the agents work.
    pub(super) fn is_open(&self, roots: Vec<PathBuf>, trusted: bool, modes: &HashMap<u64, Mode>, above: HashMap<u64, Vec<u64>>) {
        let mut open = self.open();
        open.above = above;
        if open.roots != roots {
            open.folders = Folders::new(roots.iter().cloned());
            open.game = roots.iter().any(|root| root.join("project.hor").is_file());
            open.roots = roots;
        }
        for (chat, gate) in &mut open.gates {
            gate.trusted = trusted;
            if let Some(mode) = modes.get(chat) {
                gate.mode = *mode;
            }
        }
        if open.gates.keys().any(|chat| !modes.contains_key(chat)) {
            let there: HashSet<u64> = modes.keys().copied().collect();
            for chat in open.gates.keys().filter(|chat| !there.contains(chat)) {
                self.games.forget(*chat);
            }
            open.gates.retain(|chat, _| there.contains(chat));
            open.codes.retain(|chat, _| chat.is_none_or(|chat| there.contains(&chat)));
            self.touched().keep(|chat| there.contains(&chat));
        }
    }

    pub(super) fn folders(&self) -> Folders {
        self.open().folders.clone()
    }

    /// A word that lets a program call for `chat`. What the person allowed the chat before still holds.
    pub(super) fn new_ticket(&self, chat: u64, gate: Gate) -> String {
        let ticket = horizon_agent::link::random_word();
        let mut open = self.open();
        open.tickets.insert(ticket.clone(), chat);
        open.gates.entry(chat).or_insert(gate);
        ticket
    }

    pub(super) fn forget_tickets(&self, chat: u64) {
        self.open().tickets.retain(|_, of| *of != chat);
    }

    /// How many calls there were since this was asked last.
    pub(super) fn take_calls(&self) -> usize {
        self.calls.swap(0, Ordering::Relaxed)
    }

    /// What the calls did since this was asked last, each with its chat.
    pub(super) fn take_steps(&self) -> Vec<(u64, Step)> {
        std::mem::take(&mut *self.steps.lock().unwrap_or_else(PoisonError::into_inner))
    }

    fn tell(&self, chat: u64, step: Step) {
        self.steps.lock().unwrap_or_else(PoisonError::into_inner).push((chat, step));
        self.wake();
    }

    /// Lets the window do something and waits for it. When the window is busy for too long nothing is done, now or later.
    pub(super) fn in_window<R: Send + 'static>(&self, work: impl FnOnce(&mut HexApp) -> R + Send + 'static) -> Result<R, String> {
        const CLOSED: &str = "Hex was closed.";
        let (send, done) = mpsc::channel();
        // Whoever comes first, the window that begins or the call that gives up.
        let begun = Arc::new(AtomicBool::new(false));
        let theirs = Arc::clone(&begun);
        let job: Job = Box::new(move |hex| {
            if !theirs.swap(true, Ordering::SeqCst) {
                let _ = send.send(work(hex));
            }
        });
        self.jobs.send(job).map_err(|_| CLOSED.to_owned())?;
        self.wake();
        match done.recv_timeout(FOR_THE_WINDOW) {
            Ok(result) => Ok(result),
            Err(RecvTimeoutError::Disconnected) => Err(CLOSED.to_owned()),
            Err(RecvTimeoutError::Timeout) if begun.swap(true, Ordering::SeqCst) => done.recv().map_err(|_| CLOSED.to_owned()),
            Err(RecvTimeoutError::Timeout) => Err("Hex is busy and nothing was done. A question may be open in its window.".to_owned()),
        }
    }

    /// Asks the person whether a call may go on, and waits for as long as they take.
    fn ask(&self, chat: Option<u64>, call: u64, (tool, does): (&'static Tool, Does), arguments: &Map<String, Value>, once: bool, cancel: &Cancel) -> Result<(), String> {
        let (reply, said) = mpsc::channel();
        let wants = tool.wants(arguments);
        let kind = once.then(|| if does == Does::Change { super::ALL_CHANGES } else { tool.runs() });
        let number = self.in_window(move |hex| hex.agent_tools_ask(chat, call, &wants, kind, reply))?;
        loop {
            match said.recv_timeout(Duration::from_millis(200)) {
                Ok(Said::Yes | Said::Always) => return Ok(()),
                Ok(Said::ForThisChat) => {
                    if let Some(chat) = chat
                        && let Some(gate) = self.open().gates.get_mut(&chat)
                    {
                        gate.allow(tool, does);
                    }
                    return Ok(());
                }
                Ok(Said::No | Said::This(_)) => return Err("The person said no. Ask them what they want instead, and don't try it in another way.".to_owned()),
                Err(RecvTimeoutError::Disconnected) => return Err("Nobody answered, so nothing was done.".to_owned()),
                Err(RecvTimeoutError::Timeout) if cancel.is_stopped() => {
                    let _ = self.in_window(move |hex| hex.agent_tools_forget_question(number));
                    return Err("Stopped.".to_owned());
                }
                Err(RecvTimeoutError::Timeout) => {}
            }
        }
    }

    /// The tools for code of a chat.
    pub(super) fn code_of(&self, chat: Option<u64>) -> Option<Arc<Code>> {
        let host = self.me.upgrade()?;
        let mut open = self.open();
        let made = open.codes.entry(chat).or_insert_with(|| Arc::new(Code::new(Arc::new(Desk { host, chat }), Arc::clone(&self.files))));
        Some(Arc::clone(made))
    }

    fn run(&self, chat: Option<u64>, tool: &str, arguments: Map<String, Value>, cancel: &Cancel) -> Answer {
        let arguments = Value::Object(arguments);
        let Some(host) = self.me.upgrade() else { return Answer::error("Hex was closed.") };
        let desk = Desk { host, chat };
        match tool {
            "run_tests" => desk.run_tests(arguments, cancel).into(),
            "build" => desk.build(arguments, cancel).into(),
            "history" => desk.history(arguments).into(),
            "docs" => docs(arguments).into(),
            "scene_read" => desk.scene_read(arguments).into(),
            "scene_measure" => desk.scene_measure(arguments, cancel).into(),
            "scene_edit" => desk.scene_edit(arguments, cancel).into(),
            "terrain" => desk.terrain(arguments, cancel).into(),
            "assets" => desk.assets(arguments),
            "screenshot" => desk.screenshot(arguments, cancel),
            "film" => desk.film(arguments, cancel),
            "play" => desk.play(arguments, cancel).into(),
            "debug" => desk.debug(arguments, cancel).into(),
            "send_input" => desk.send_input(arguments, cancel),
            "time_travel" => desk.time_travel(arguments, cancel).into(),
            "crash" => desk.crash(arguments, cancel),
            "evaluate" => desk.evaluate(arguments, cancel).into(),
            "log" => desk.log(arguments, cancel).into(),
            "measure" => desk.measure(arguments, cancel).into(),
            "show" => self.show(chat, arguments).into(),
            "agents" => desk.agents(arguments, cancel).into(),
            _ => match self.code_of(chat).and_then(|code| code.call(tool, arguments, cancel)) {
                Some(answer) => answer,
                None => Answer::error(format!("There is no tool {tool}.")),
            },
        }
    }

    fn show(&self, chat: Option<u64>, arguments: Value) -> Result<String, String> {
        let asked: Show = code::arguments(arguments)?;
        let folders = self.folders();
        let path = asked.path.as_deref().map(|path| folders.resolve(path)).transpose()?;
        self.in_window(move |hex| hex.agent_tools_show(chat, path, &asked))?
    }
}

impl Answers for Host {
    fn hello(&self, ticket: Option<&str>, folder: &Path) -> Hello {
        let folder = horizon_agent::place::real(folder).unwrap_or_else(|| folder.to_path_buf());
        let (is_open, game, main) = {
            let open = self.open();
            // Who has a ticket was started from here, and may stand in the folder of a plugin.
            let is_open = ticket.is_some_and(|ticket| open.tickets.contains_key(ticket)) || open.folders.contain(&folder);
            (is_open, open.game, open.folders.main().to_path_buf())
        };
        Hello {
            open: is_open,
            game,
            about: if is_open { format!("{}\n\n{}", about_tmp(), horizon_agent::files::overview(&main, MOST_OF_PROJECT)).trim_start().to_owned() } else { String::new() },
            version: crate::VERSION.to_owned(),
            tools: TOOLS.iter().map(|&name| name.to_owned()).collect(),
        }
    }

    fn call(&self, ticket: Option<&str>, tool: &str, arguments: Map<String, Value>, cancel: &Cancel) -> Answer {
        let Some(known) = catalog::find(tool).filter(|_| TOOLS.contains(&tool)) else {
            return Answer::error(format!("There is no tool {tool}. The tools are {}.", TOOLS.join(", ")));
        };
        self.calls.fetch_add(1, Ordering::Relaxed);
        let does = known.does(&arguments);
        let (chat, verdict) = {
            let open = self.open();
            let chat = match ticket {
                None => None,
                Some(ticket) => match open.tickets.get(ticket) {
                    Some(chat) => Some(*chat),
                    None => return Answer::error("The turn that this call belongs to is over."),
                },
            };
            let verdict = match chat.and_then(|chat| open.gates.get(&chat)) {
                Some(gate) => match gate.judge(known, does) {
                    Verdict::Ask { once: true } if chat.is_some_and(|chat| open.was_allowed_above(chat, known, does)) => Verdict::Go,
                    verdict => verdict,
                },
                None if does == Does::Look => Verdict::Go,
                None => Verdict::No(OUTSIDE),
            };
            (chat, verdict)
        };
        let step = chat.map(|chat| (chat, Step::begins(steps::next_number(), tool, &arguments), arguments.clone()));
        if let Some((chat, step, _)) = &step {
            self.tell(*chat, step.clone());
        }
        let number = step.as_ref().map_or(0, |(_, step, _)| step.number);
        CALL.set(number);
        let mut begun = Instant::now();
        let allowed = match verdict {
            Verdict::Go => Ok(()),
            Verdict::No(why) => Err(why.to_owned()),
            Verdict::Ask { once } => self.ask(chat, number, (known, does), &arguments, once, cancel),
        };
        let answer = match allowed {
            Ok(()) => {
                // How long the person took to answer isn't how long it took.
                begun = Instant::now();
                self.run(chat, tool, arguments, cancel)
            }
            Err(why) => Answer::error(why),
        };
        if let Some((chat, mut step, arguments)) = step {
            step.ends(&arguments, &answer.said(), answer.failed, begun.elapsed());
            if let Some(folder) = super::images() {
                step.images = answer.images().filter_map(|(mime, bytes)| steps::keep_image(&folder, mime, &bytes)).collect();
            }
            self.tell(chat, step);
        }
        answer
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use horizon_agent::Project;

    fn host_with(root: &Path) -> (Arc<Host>, Receiver<Job>) {
        let (host, jobs) = Host::new();
        host.is_open(vec![root.to_path_buf()], true, &HashMap::from([(7, Mode::Plan)]), HashMap::new());
        (host, jobs)
    }

    fn arguments(value: Value) -> Map<String, Value> {
        value.as_object().expect("an object").clone()
    }

    #[test]
    fn a_ticket_says_what_a_call_may_do_and_ends_with_its_turn() {
        let folder = tempfile::tempdir().expect("a folder");
        let (host, _jobs) = host_with(folder.path());
        let edit = || arguments(serde_json::json!({ "path": "a.txt", "content": "x" }));
        let said = |ticket: Option<&str>| host.call(ticket, "edit_file", edit(), &Cancel::default()).said();
        assert_eq!(said(None), OUTSIDE);
        assert!(said(Some("guessed")).contains("is over"));
        let ticket = host.new_ticket(7, Gate::new(Mode::Plan, true));
        assert!(said(Some(&ticket)).contains("only plans"));
        host.forget_tickets(7);
        assert!(said(Some(&ticket)).contains("is over"));
        assert!(!folder.path().join("a.txt").exists());
        assert_eq!(host.take_calls(), 4);
        // Only what a chat calls becomes a row, and that at its beginning and at its end.
        let rows: Vec<(u64, bool, String)> = host.take_steps().into_iter().map(|(chat, step)| (chat, step.runs, step.line())).collect();
        assert_eq!(rows[0], (7, true, "Writes a.txt".to_owned()));
        assert!(rows.len() == 2 && !rows[1].1 && rows[1].2.starts_with("Wrote a.txt, ") && rows[1].2.contains("only plans"), "{rows:?}");
    }

    #[test]
    fn what_was_allowed_in_a_chat_holds_for_its_agents_and_not_the_other_way() {
        let folder = tempfile::tempdir().expect("a folder");
        let (host, _jobs) = Host::new();
        let modes = HashMap::from([(1, Mode::Ask), (2, Mode::Ask), (3, Mode::Ask)]);
        host.is_open(vec![folder.path().to_path_buf()], true, &modes, HashMap::from([(2, vec![1])]));
        for chat in [1, 2, 3] {
            host.new_ticket(chat, Gate::new(Mode::Ask, true));
        }
        let play = catalog::find("play").expect("it is there");
        let may = |chat: u64| host.open().was_allowed_above(chat, play, Does::Run);
        assert!(![1, 2, 3].into_iter().any(may));
        host.open().gates.get_mut(&2).expect("it has one").allow(play, Does::Run);
        assert!(!may(1), "a yes for an agent is for that one");
        host.open().gates.get_mut(&1).expect("it has one").allow(play, Does::Run);
        assert_eq!([1, 2, 3].map(may), [false, true, false]);
    }

    #[test]
    fn a_window_that_does_not_answer_does_nothing_later() {
        let folder = tempfile::tempdir().expect("a folder");
        let (host, jobs) = host_with(folder.path());
        drop(jobs);
        assert_eq!(host.in_window(|_| ()).expect_err("nobody is there"), "Hex was closed.");
        let desk = Desk { host: Arc::clone(&host), chat: None };
        assert!(desk.unsaved().is_empty());
    }

    #[test]
    fn each_tool_that_runs_here_is_in_the_catalogue() {
        for name in TOOLS {
            assert!(catalog::find(name).is_some(), "{name}");
        }
        let folder = tempfile::tempdir().expect("a folder");
        let (host, _jobs) = host_with(folder.path());
        assert!(host.hello(None, folder.path()).open);
        assert!(!host.hello(None, &std::env::temp_dir()).open);
        assert!(!host.hello(Some("guessed"), &std::env::temp_dir()).open);
        let ticket = host.new_ticket(7, Gate::new(Mode::Plan, true));
        assert!(host.hello(Some(&ticket), &std::env::temp_dir()).open);
        assert!(host.call(None, "fly", Map::new(), &Cancel::default()).said().starts_with("There is no tool fly."));
    }
}
