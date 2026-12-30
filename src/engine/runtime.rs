//! The existing Horizon editor bridge, scoped to one preview process.

use glam::Vec2;
use std::collections::{HashMap, VecDeque};
use std::io;
use std::process::Command;
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use horizon::bridge::drive::Drive;
use horizon::bridge::{
    BridgeControlAction, BridgeMessage, HelloAck, HelloMessage, MemoryLink, Metrics,
    PROTOCOL_VERSION, PumpHandle, debug,
};
use horizon_bridge::editor::{Caller, GameDoor};
use horizon_ui::LineHeat;
use serde_json::{Value, json};

use super::states::{GameState, parse_states};
use crate::hidl_project::values::Measured;

/// One off-thread `thread func` or `par map` task span reported by the runtime profiler.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct WorkerTaskSpan {
    pub id: u64,
    pub worker: usize,
    pub name: String,
    pub start_ms: f32,
    pub duration_ms: f32,
    pub spawn_tick: u64,
    pub await_tick: u64,
    pub spawn_ms: f32,
    pub await_ms: f32,
}

/// Where the game's time-travel ring is: the tick it shows and the ticks it can go back to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct History {
    pub tick: u64,
    pub oldest: u64,
    pub newest: u64,
    /// The first tick that came out as another one when it was played again. From then on only the ticks can be shown
    /// that the game kept as a whole, about one a second.
    pub differs_at: Option<u64>,
    /// The first tick after all that was loaded while the game ran. The same goes for the ticks before it.
    pub exact_from: u64,
}

impl History {
    /// How much of the time line, from its left end, has only about one tick a second to show.
    pub fn share_of_whole_ticks(&self) -> f32 {
        if self.differs_at.is_some() {
            return 1.0;
        }
        let span = self.newest.saturating_sub(self.oldest).max(1);
        (self.exact_from.saturating_sub(self.oldest) as f32 / span as f32).min(1.0)
    }
}

#[derive(Default)]
pub(crate) struct Sample {
    pub rows: Option<Vec<(usize, String, bool)>>,
    pub metrics: Option<Metrics>,
    pub worker_count: Option<usize>,
    pub worker_tasks: Option<Vec<WorkerTaskSpan>>,
    pub logs: Vec<(String, bool)>,
    pub paused: Option<bool>,
    /// The scene the game is in, as a path in the project.
    pub scene: Option<String>,
    /// How often the lines of the game's scripts ran, with the path the game knows each script
    /// by. The lines count from zero, like the editor's.
    pub heat: Option<Vec<(String, LineHeat)>>,
    /// Given when it changed.
    pub history: Option<History>,
    /// All states of the game that were saved.
    pub states: Option<Vec<GameState>>,
    /// What the game says to something the user asked for, and whether it refused.
    pub told: Option<(String, bool)>,
    /// A state that wasn't loaded while the present game was to be kept, and why.
    pub not_loaded: Option<(String, String)>,
    /// What differs now from when the preview was first seen, as the bridge lists it.
    pub changes: Option<Value>,
    /// Which entity of the scene each id of the game is, `None` for one made while it ran.
    pub entities: Option<Vec<(u64, Option<String>)>>,
    /// The path a replay of the recorded inputs takes, oldest first, as tick, place and turn.
    pub replay: Option<Vec<(u32, Vec2, f32)>>,
    /// What the game found where it was asked to look.
    pub picked: Option<Picked>,
    pub ribbon: Option<Ribbon>,
    /// Scripts that the game has taken, with their text. What it says of their lines counts in that from here on.
    pub taken: Vec<(String, String)>,
}

/// An entity the game picked at a point.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Picked {
    pub name: String,
    pub scene_path: Option<String>,
    /// The script and line, from one, that last moved it.
    pub writer: Option<(String, usize)>,
}

/// What is wrong with the scripts that a running game was sent.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Trouble {
    /// Why it still runs some of its old scripts.
    pub refused: Option<Refusal>,
    /// The new ones run, but something in them failed when they came. With what failed, and the scripts that came.
    pub failed: Option<(String, Vec<String>)>,
}

impl Trouble {
    /// A few words for the view of the game, and a sentence.
    pub fn says(&self) -> Option<(&'static str, &'static str)> {
        match self {
            Self { refused: Some(_), .. } => Some(("Running old scripts", "The game still runs the old scripts")),
            Self { failed: Some(_), .. } => Some(("Script update failed", "The game runs the new scripts. One of them failed.")),
            _ => None,
        }
    }

    fn refuse(&mut self, save: i64, why: Option<String>, scripts: Vec<String>) {
        let why = why.unwrap_or_else(|| "No reason reported by the game".into());
        self.refused = Some(Refusal { save, why, scripts, settled: Vec::new() });
    }

    /// The game has `scripts` now. Others that it refused before still wait.
    fn settle(&mut self, scripts: Vec<String>) {
        let Some(refused) = &mut self.refused else { return };
        refused.scripts.retain(|script| !scripts.contains(script));
        refused.settled.extend(scripts);
        if refused.scripts.is_empty() {
            self.refused = None;
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Refusal {
    /// The number of the save, so that the same mistake in the next one is said again.
    pub save: i64,
    /// All that is wrong, a line for each with its file and line where they are known.
    pub why: String,
    /// The scripts that the game doesn't have yet, as it calls them.
    pub scripts: Vec<String>,
    /// Those that it has taken since. What `why` says of them is over.
    pub settled: Vec<String>,
}

/// What a time-travel message asked for, so that its answer is read as that.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ask {
    /// Asked on the game's own schedule: a failure is not worth telling.
    Quiet,
    /// Asked by the user.
    User,
    Entities,
    Replay,
    Pick,
    Ribbon,
    /// Asked by the user, to do something with a state.
    State,
    /// Asked by the user, to load a state.
    Load,
    States,
    /// Scripts were sent. How they compiled comes in a message of its own.
    Scripts,
    /// Asked by an agent, who waits for the answer.
    Agent,
}

/// A script as the game calls it, and its text. An empty one says that the script is gone.
pub(crate) type Script = (String, String);

/// Where the answer to a question of an agent goes.
type Reply = std::sync::mpsc::Sender<Result<Value, String>>;

/// How often the states are asked for. Going back or another scene also changes which of them fit.
const STATES_EVERY: Duration = Duration::from_secs(1);

/// How long the longest time that a tick took for the history is shown. The dear ticks come once in up to five seconds.
const LONGEST_KEPT: Duration = Duration::from_secs(5);

/// How often the key presses and pinned values are asked for while the game records.
const RIBBON_EVERY: Duration = Duration::from_millis(250);

/// What the running game says for the history ribbon.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Ribbon {
    /// The tick the values are of.
    pub tick: u64,
    /// The ticks with a key press that were not told before.
    pub pressed: Vec<u64>,
    /// The pinned values, by the name they were pinned with.
    pub values: Vec<(String, String)>,
}

/// How often the entities are matched to the scene again.
const ENTITIES_EVERY: Duration = Duration::from_secs(2);

/// How often the line heat is asked for while the game runs.
const HEAT_EVERY: Duration = Duration::from_secs(1);
/// How long to wait after the game said that it has no line heat (no scripts, an older player).
const HEAT_RETRY: Duration = Duration::from_secs(10);
/// The most lines of heat taken from one answer.
const MOST_HEAT_LINES: usize = 100_000;
/// How often the live entities and the tick are asked for.
const LIVE_EVERY: Duration = Duration::from_millis(100);

pub(crate) struct Runtime {
    door: GameDoor,
    connection: Option<(MemoryLink, PumpHandle)>,
    connected: bool,
    refresh: Instant,
    checkpoints: VecDeque<Value>,
    request: i64,
    /// Whether the line heat is on screen. A game counts lines while it is asked for them, and runs its
    /// scripts as compiled code while it is not.
    shows_heat: bool,
    /// Whether the game shows what its scripts draw, as far as it was told. It does until it hears otherwise.
    shows_drawings: bool,
    /// When the line heat is asked for next.
    heat_due: Instant,
    live_due: Instant,
    /// Not asked for the tick again before this, after the game said that it keeps none.
    status_due: Instant,
    history: Option<History>,
    /// What the history takes, nothing while there is none.
    measured: Option<Measured>,
    /// The game is held by its time-travel ring, which its own resume has to let go.
    rewound: bool,
    /// The time-travel messages not answered yet, oldest first.
    asked: VecDeque<Ask>,
    /// When the entities are asked for next.
    entities_due: Instant,
    states_due: Instant,
    /// The longest time a tick took for the history, as the last answers said it.
    longest: VecDeque<(Instant, f32)>,
    /// The state that is being loaded while the present game is kept.
    loading: Option<String>,
    ribbon_due: Instant,
    /// The newest tick whose key presses were told.
    ribbon_after: u64,
    /// The names whose values the ribbon draws.
    pinned: Vec<String>,
    /// Takes what the game says to the debugger that looks into its scripts.
    debugger: Option<debug::Inbox>,
    /// The game has a scene, so it can take scripts.
    is_ready: bool,
    /// Scripts that were saved before that, the newest text of each. The game may have read their files before.
    waiting: Vec<Script>,
    /// Scripts that were sent, those of one save together, until the game says which number that save has.
    sent: VecDeque<Vec<Script>>,
    /// Those that it has not taken yet, by the number of their save, the oldest first.
    numbered: Vec<(i64, String, String)>,
    /// The newest save of scripts that the game has told the end of.
    told: i64,
    trouble: Trouble,
    /// Agents who play or look, by the number of their question, and those who asked for a time-travel message, the oldest
    /// first. When the game is gone their ends are dropped, which tells them.
    played: HashMap<i64, Reply>,
    traveled: VecDeque<Reply>,
}

impl Runtime {
    pub fn listen() -> io::Result<Self> {
        Ok(Self {
            door: GameDoor::open()?,
            connection: None,
            connected: false,
            refresh: Instant::now(),
            checkpoints: VecDeque::new(),
            request: 0,
            shows_heat: false,
            shows_drawings: true,
            heat_due: Instant::now(),
            live_due: Instant::now(),
            status_due: Instant::now(),
            history: None,
            measured: None,
            longest: VecDeque::new(),
            loading: None,
            rewound: false,
            asked: VecDeque::with_capacity(64),
            entities_due: Instant::now(),
            states_due: Instant::now(),
            ribbon_due: Instant::now(),
            ribbon_after: 0,
            pinned: Vec::new(),
            debugger: None,
            is_ready: false,
            waiting: Vec::new(),
            sent: VecDeque::new(),
            numbered: Vec::new(),
            told: 0,
            trouble: Trouble::default(),
            played: HashMap::new(),
            traveled: VecDeque::new(),
        })
    }

    /// Asks the game something for an agent, who waits for the answer elsewhere. `None` when there is no game that listens.
    pub fn drive(&mut self, what: Drive) -> Option<Receiver<Result<Value, String>>> {
        self.request += 1;
        let request_id = self.request;
        let (reply, answer) = channel();
        if !self.connected || !self.send(&BridgeMessage::Drive { request_id, what }) {
            return None;
        }
        self.played.insert(request_id, reply);
        Some(answer)
    }

    /// Sends a time-travel message for an agent, who waits for the answer elsewhere.
    pub fn travel_for_agent(&mut self, op: &str, args: Value) -> Option<Receiver<Result<Value, String>>> {
        let (reply, answer) = channel();
        if !self.connected || !self.travel(op, args, Ask::Agent) {
            return None;
        }
        self.traveled.push_back(reply);
        Some(answer)
    }

    /// Where the game gets in touch.
    pub fn endpoint(&self) -> &str {
        self.door.endpoint()
    }

    /// Lets the program in that is about to start as the game. Nobody else is.
    pub fn let_in(&self, program: &mut Command) {
        self.door.let_in(program);
    }

    /// Takes a game that has said hello. One of another version hears that it isn't taken.
    fn greet(&mut self, hello: &HelloMessage) {
        let accepted = hello.protocol_version == PROTOCOL_VERSION;
        self.connected = accepted
            && self.send(&BridgeMessage::HelloAck(HelloAck {
                protocol_version: PROTOCOL_VERSION,
                accepted,
                width: None,
                height: None,
                scale: None,
                transport: None,
                hdr: None,
            }));
        if self.connected {
            // A game that starts anew was told nothing yet.
            self.shows_drawings = true;
            self.forget_sent();
            (self.told, self.trouble) = (0, Trouble::default());
            self.refresh = Instant::now() - Duration::from_secs(1);
        }
    }

    pub fn send(&mut self, message: &BridgeMessage) -> bool {
        self.connection
            .as_mut()
            .is_some_and(|(link, _)| link.send(message).is_ok())
    }

    pub fn show_heat(&mut self, shown: bool) {
        self.shows_heat = shown;
    }

    /// Tells the game whether to show what its scripts draw with `debug`. Nothing is sent while it knows.
    pub fn show_drawings(&mut self, on: bool) {
        if self.connected
            && self.shows_drawings != on
            && self.send(&BridgeMessage::Other(json!({ "type": "script_drawings", "on": on })))
        {
            self.shows_drawings = on;
        }
    }

    /// Streams for the debugger that looks into the scripts of the game.
    pub fn debugger(&mut self) -> Option<(debug::Input, debug::Output)> {
        let (link, _) = self.connection.as_ref().filter(|_| self.connected)?;
        let (inbox, input, output) = debug::over(link.clone());
        self.debugger = Some(inbox);
        Some((input, output))
    }

    /// Whether the game has said hello, before which it takes no messages.
    pub fn connected(&self) -> bool {
        self.connected
    }

    pub fn control(&mut self, action: BridgeControlAction) -> bool {
        // Pausing and stepping show the heat of the moment, not of up to a second ago
        self.heat_due = Instant::now();
        if self.connected && self.rewound && matches!(action, BridgeControlAction::Resume) {
            self.rewound = false;
            self.travel("resume", Value::Null, Ask::Quiet);
        }
        self.connected
            && self.send(&BridgeMessage::Control {
                action,
                value: None,
            })
    }

    /// Sends a time-travel command and remembers whether its failure is worth telling.
    fn travel(&mut self, op: &str, args: Value, asked: Ask) -> bool {
        let sent = self.send(&BridgeMessage::TimeTravel {
            op: op.to_owned(),
            args,
        });
        if sent {
            if self.asked.len() == 64 {
                match self.asked.pop_front() {
                    Some(Ask::Scripts) => _ = self.sent.pop_front(),
                    Some(Ask::Agent) => _ = self.traveled.pop_front(),
                    _ => {}
                }
            }
            self.asked.push_back(asked);
        }
        sent
    }

    /// Says which pinned values the game is to be asked for.
    pub fn set_pinned<'a>(&mut self, names: impl Iterator<Item = &'a str> + Clone) {
        if !self.pinned.iter().map(String::as_str).eq(names.clone()) {
            self.pinned = names.map(str::to_owned).collect();
        }
    }

    /// Saves, loads, renames or deletes a state of the game. What it says to that comes with a later look.
    pub fn with_state(&mut self, op: &str, args: Value) -> bool {
        self.connected && self.travel(op, args, Ask::State) && self.travel("states", Value::Null, Ask::States)
    }

    /// Loads a state. With `keep_as` the present game becomes the state of that name, or nothing is loaded.
    pub fn load_state(&mut self, name: &str, keep_as: Option<&str>) -> bool {
        let mut args = json!({ "name": name });
        if let Some(keep_as) = keep_as {
            args["keepAs"] = keep_as.into();
        }
        self.loading = keep_as.map(|_| name.to_owned());
        self.connected && self.travel("load_state", args, Ask::Load) && self.travel("states", Value::Null, Ask::States)
    }

    /// What the history of the running game takes, when it keeps one.
    pub const fn measured(&self) -> Option<Measured> {
        self.measured
    }

    /// The tick and the kept ticks of the running game, when it keeps any.
    pub fn history(&self) -> Option<History> {
        self.history
    }

    /// Whether the game is held on an earlier moment than the newest it recorded.
    pub fn viewing_past(&self) -> bool {
        self.rewound
            && self
                .history
                .is_some_and(|history| history.tick < history.newest)
    }

    /// Takes the whole game, its world and the variables of its scripts, back to `tick`, and
    /// holds it there.
    pub fn rewind_to_tick(&mut self, tick: u64) -> bool {
        let Some(history) = self.history else {
            return false;
        };
        if !self.connected {
            return false;
        }
        let tick = tick.clamp(history.oldest, history.newest.max(history.oldest));
        if !self.rewound {
            self.travel("pause", Value::Null, Ask::Quiet);
            self.rewound = true;
        }
        self.heat_due = Instant::now();
        let sent = self.travel("rewind_to_tick", json!({ "tick": tick }), Ask::User);
        if sent {
            self.states_due = Instant::now();
            // Shown at once; the next status corrects it when the game refused.
            self.history = Some(History { tick, ..history });
        }
        sent
    }

    /// Swaps `scripts` of the running game for new ones, all at the same time, keeping what lives. Those that don't compile are
    /// refused by the game, which keeps the ones it runs, see [`trouble`](Self::trouble). A game that is still starting gets them
    /// as soon as it can take them.
    pub fn reload_scripts(&mut self, scripts: Vec<Script>) {
        if !self.is_ready {
            self.waiting.retain(|(waits, _)| !scripts.iter().any(|(name, _)| name == waits));
            self.waiting.extend(scripts);
            return;
        }
        let sources: Vec<_> = scripts.iter().map(|(name, text)| json!({ "path": name, "text": text })).collect();
        if self.travel("reload_scripts", json!({ "sources": sources }), Ask::Scripts) {
            self.sent.push_back(scripts);
        }
    }

    /// The text of `name` that the game compiled for `save`, the newest until then.
    fn compiled(&mut self, save: i64, name: &str) -> Option<String> {
        let is_it = |(number, script, _): &(i64, String, String)| *number <= save && script == name;
        let at = self.numbered.iter().rposition(is_it)?;
        let (_, _, text) = self.numbered.remove(at);
        self.numbered.retain(|script| !is_it(script));
        Some(text)
    }

    fn forget_sent(&mut self) {
        self.is_ready = false;
        self.sent.clear();
        self.numbered.clear();
    }

    /// What is wrong with the scripts that were sent, until the game takes newer ones or ends.
    pub fn trouble(&self) -> &Trouble {
        &self.trouble
    }

    /// Asks where `entity` (a scene path or a name) would have gone from `tick` with the script
    /// `name` as `text`, or with `overrides` of its numbers. The game changes nothing.
    pub fn preview_replay(
        &mut self,
        entity: &str,
        script: Option<(&str, &str)>,
        overrides: &[(&str, &str, f64)],
    ) -> bool {
        let Some(history) = self.history else {
            return false;
        };
        let sources = script.map(|(name, text)| json!([{ "path": name, "text": text }]));
        let overrides: Vec<Value> = overrides
            .iter()
            .map(|(instance, field, value)| {
                json!({ "instance": instance, "field": field, "value": value })
            })
            .collect();
        let mut args = json!({ "entity": entity, "tick": history.oldest, "overrides": overrides });
        if let Some(sources) = sources {
            args["sources"] = sources;
        }
        self.connected && self.travel("preview_replay", args, Ask::Replay)
    }

    /// Asks what is at a place of the game's world.
    pub fn pick_at(&mut self, world: Vec2) -> bool {
        self.connected
            && self.travel(
                "pick_at",
                json!({ "world_x": world.x, "world_y": world.y }),
                Ask::Pick,
            )
    }

    pub fn step(&mut self) -> bool {
        if !self.connected {
            return false;
        }
        if self.rewound {
            self.heat_due = Instant::now();
            return self.travel("step", Value::Null, Ask::User);
        }
        // The step goes out right behind the question for the state before it, and the game takes both in this order. A game with a
        // history of its own answers no such question, and a step that waited for the answer came after what was asked for next.
        self.request += 1;
        self.send(&BridgeMessage::CaptureStateSnapshot { request_id: Some(self.request) }) && self.control(BridgeControlAction::Step)
    }

    pub fn back(&mut self) -> bool {
        if !self.connected {
            return false;
        }
        // The game's own ring goes back with the variables of its scripts; a snapshot of Hex's
        // only if the game has no ring.
        if let Some(history) = self.history
            && history.tick > history.oldest
        {
            return self.rewind_to_tick(history.tick - 1);
        }
        let Some(snapshot) = self.checkpoints.back().cloned() else {
            return false;
        };
        self.request += 1;
        if self.send(&BridgeMessage::RestoreStateSnapshot {
            request_id: Some(self.request),
            snapshot,
        }) {
            self.checkpoints.pop_back();
            self.heat_due = Instant::now();
            true
        } else {
            false
        }
    }

    pub fn poll(&mut self) -> Sample {
        let mut sample = Sample::default();
        if self.connection.is_none() {
            if let Some(Caller { link, pump, hello }) = self.door.game() {
                self.connection = Some((link, pump));
                self.greet(&hello);
            }
            return sample;
        }
        let mut messages = Vec::new();
        if let Some((link, pump)) = &mut self.connection {
            for _ in 0..80 {
                match link.try_read_message() {
                    Ok(Some(message)) => messages.push(message),
                    _ => break,
                }
            }
            if (link.is_closed() || pump.is_finished()) && messages.is_empty() {
                self.connected = false;
                self.connection = None;
                self.debugger = None;
                self.checkpoints.clear();
                self.history = None;
                self.measured = None;
                self.longest.clear();
                self.loading = None;
                self.rewound = false;
                self.asked.clear();
                self.played.clear();
                self.traveled.clear();
                self.forget_sent();
                (self.told, self.trouble) = (0, Trouble::default());
                sample.rows = Some(Vec::new());
            }
        }
        for message in messages {
            if !self.connected {
                continue;
            }
            match message {
                BridgeMessage::Driven(driven) => {
                    if let Some(reply) = self.played.remove(&driven.request_id) {
                        let _ = reply.send(driven.result);
                    }
                }
                message if debug::packet(&message).is_some() => {
                    if let (Some(inbox), Some(packet)) = (&self.debugger, debug::packet(&message))
                        && !inbox.push(packet)
                    {
                        self.debugger = None;
                    }
                }
                BridgeMessage::State(state) => {
                    sample.paused = Some(state.paused);
                    sample.scene = Some(state.scene_name).filter(|scene| scene.ends_with(".scene.hor"));
                }
                // Said without being asked, when a state is ready that a debugger held up.
                BridgeMessage::TimeTravelState { state, .. } if state["news"] == true => {
                    sample.states = parse_states(&state).or(sample.states);
                }
                BridgeMessage::TimeTravelState { ok, state, error } => {
                    let asked = self.asked.pop_front().unwrap_or(Ask::Quiet);
                    self.is_ready |= ok;
                    if asked == Ask::Agent {
                        if let Some(reply) = self.traveled.pop_front() {
                            let refused = || error.clone().unwrap_or_else(|| "Rejected by the game".into());
                            let _ = reply.send(if ok { Ok(state.clone()) } else { Err(refused()) });
                        }
                        // What an agent goes back to is where the person's timeline stands too.
                        if ok && let Some(history) = parse_history(&state) {
                            self.rewound |= history.tick < history.newest;
                        }
                    }
                    // An older game has no ribbon to tell of; nothing else is held up by it.
                    if asked == Ask::Ribbon && !ok {
                        self.ribbon_due = Instant::now() + HEAT_RETRY;
                        continue;
                    }
                    // An older game knows no states, which nobody has to hear.
                    if !ok && matches!(asked, Ask::State | Ask::Load | Ask::States) {
                        let why = error.unwrap_or_else(|| "Rejected by the game".into());
                        match self.loading.take_if(|_| asked == Ask::Load) {
                            Some(name) => sample.not_loaded = Some((name, why)),
                            None if asked != Ask::States => sample.told = Some((why, true)),
                            None => {}
                        }
                        continue;
                    }
                    if asked == Ask::Scripts
                        && let Some(scripts) = self.sent.pop_front()
                    {
                        // It can't take any scripts while it runs, so there is no save to hear more of.
                        if !ok {
                            self.trouble.refuse(self.told, error, scripts.into_iter().map(|(name, _)| name).collect());
                            continue;
                        }
                        if let Some(save) = state["save"].as_i64() {
                            self.numbered.extend(scripts.into_iter().map(|(name, text)| (save, name, text)));
                        }
                    }
                    match asked {
                        Ask::Ribbon => {
                            let ribbon = parse_ribbon(&state);
                            if let Some(history) = parse_history(&state) {
                                self.ribbon_after = history.newest;
                            }
                            sample.ribbon = Some(ribbon);
                        }
                        Ask::Entities if ok => {
                            sample.entities = Some(parse_entities(&state));
                            sample.rows = Some(parse_rows(&state));
                        }
                        Ask::States => sample.states = parse_states(&state).or(sample.states),
                        Ask::State | Ask::Load => sample.told = state["note"].as_str().map(|note| (note.to_owned(), false)),
                        Ask::Replay if ok => sample.replay = Some(parse_trail(&state["after"])),
                        // An older game answers with an error: an empty pick then falls back to the text.
                        Ask::Pick => sample.picked = Some(parse_picked(&state).unwrap_or_default()),
                        _ => {}
                    }
                    if let Some(measured) = parse_measured(&state) {
                        self.measured = measured.map(|now| with_longest(&mut self.longest, now, Instant::now()));
                    }
                    if let Some(history) = parse_history(&state)
                        && self.history != Some(history)
                    {
                        self.history = Some(history);
                        sample.history = Some(history);
                    }
                    if let Some(heat) = parse_heat(&state) {
                        sample.heat = Some(heat);
                    } else if !ok {
                        // Nothing to say to the user unless they asked: the game has no scripts
                        self.heat_due = Instant::now() + HEAT_RETRY;
                        self.status_due = Instant::now() + HEAT_RETRY;
                        if asked == Ask::User {
                            let why = error.unwrap_or_else(|| "The game can't rewind".into());
                            sample.logs.push((why, true));
                        }
                    }
                }
                // Several saves may be told of at once, and an older one says nothing new. One that is refused names all
                // that are refused by then. One that is taken names only what the game has taken.
                BridgeMessage::ReloadResult(done) if done.kind == "scripts" => {
                    let save = done.request_id.unwrap_or(self.told);
                    if save >= self.told {
                        self.told = save;
                        let compiled: Vec<_> = (done.paths.iter())
                            .filter_map(|name| Some((name.clone(), self.compiled(save, name)?)))
                            .collect();
                        if done.ok {
                            sample.taken.extend(compiled);
                            self.trouble.failed = done.error.map(|why| (why, done.paths.clone()));
                            self.trouble.settle(done.paths);
                        } else {
                            // The game may take them later, with the next one that is saved.
                            let kept = compiled.into_iter().map(|(name, text)| (save, name, text));
                            self.numbered.splice(0..0, kept);
                            self.trouble.refuse(save, done.error, done.paths);
                        }
                    }
                }
                BridgeMessage::RuntimeChanges { changes } => sample.changes = Some(changes),
                BridgeMessage::Metrics { metrics, .. } => sample.metrics = Some(metrics),
                BridgeMessage::Log { level, message } => sample.logs.push((
                    message,
                    matches!(
                        level,
                        horizon::bridge::LogLevel::Warn | horizon::bridge::LogLevel::Error
                    ),
                )),
                BridgeMessage::Error { message, .. } => sample.logs.push((message, true)),
                BridgeMessage::Other(value)
                    if matches!(
                        value["type"].as_str(),
                        Some("worker_tasks" | "profiler_frame" | "frame_profile")
                    ) =>
                {
                    if let Some(count) = value
                        .get("workerCount")
                        .or_else(|| value.get("worker_count"))
                        .and_then(Value::as_u64)
                    {
                        sample.worker_count = Some((count as usize).clamp(1, 32));
                    }
                    let tasks = parse_worker_tasks(&value);
                    if !tasks.is_empty()
                        || value.get("workerTasks").is_some()
                        || value.get("worker_tasks").is_some()
                    {
                        sample.worker_tasks = Some(tasks);
                    }
                }
                BridgeMessage::StateSnapshot { mut snapshot, .. } => {
                    // Base bridge snapshots carry pause/timing state alone. Only keep a
                    // checkpoint when the game supplied simulation state of its own.
                    if snapshot.get("game").is_some() {
                        snapshot["paused"] = json!(true);
                        if self.checkpoints.len() == 24 {
                            self.checkpoints.pop_front();
                        }
                        self.checkpoints.push_back(snapshot);
                    }
                }
                BridgeMessage::StateRestored {
                    ok: false, error, ..
                } => {
                    sample.logs.push((
                        error.unwrap_or_else(|| "Can't restore the preview checkpoint".into()),
                        true,
                    ));
                }
                _ => {}
            }
        }
        if self.is_ready && !self.waiting.is_empty() {
            let scripts = std::mem::take(&mut self.waiting);
            self.reload_scripts(scripts);
        }
        if self.connected && self.refresh.elapsed() >= Duration::from_millis(500) {
            self.refresh = Instant::now();
            self.send(&BridgeMessage::GetMetrics {
                request_id: None,
                gpu_passes: true,
            });
        }
        if self.connected && self.shows_heat && Instant::now() >= self.heat_due {
            self.heat_due = Instant::now() + HEAT_EVERY;
            self.travel("heatmap", Value::Null, Ask::Quiet);
        }
        if self.connected && Instant::now() >= self.entities_due {
            self.entities_due = Instant::now() + ENTITIES_EVERY;
            self.travel("entities", Value::Null, Ask::Entities);
        }
        if self.connected && Instant::now() >= self.states_due {
            self.states_due = Instant::now() + STATES_EVERY;
            self.travel("states", Value::Null, Ask::States);
        }
        if let Some(history) = self.history
            && self.connected
            && Instant::now() >= self.ribbon_due
        {
            self.ribbon_due = Instant::now() + RIBBON_EVERY;
            // A rewind gives up the ticks after it; they are recorded anew.
            self.ribbon_after = self.ribbon_after.min(history.newest);
            if history.newest > self.ribbon_after || !self.pinned.is_empty() {
                let args = json!({ "after": self.ribbon_after, "names": &self.pinned });
                self.travel("ribbon", args, Ask::Ribbon);
            }
        }
        if self.connected && Instant::now() >= self.live_due {
            self.live_due = Instant::now() + LIVE_EVERY;
            self.send(&BridgeMessage::GetRuntimeChanges);
            if Instant::now() >= self.status_due {
                self.travel("status", Value::Null, Ask::Quiet);
            }
        }
        sample
    }
}

/// The tick and the kept ticks of a `status` answer, or of one that carries the status along.
fn parse_history(state: &Value) -> Option<History> {
    let status = state.get("status").unwrap_or(state);
    let tick = status.get("tick")?.as_u64()?;
    let range = status.get("range").and_then(Value::as_array);
    let end = |at: usize| range.and_then(|ends| ends.get(at)).and_then(Value::as_u64);
    Some(History {
        tick,
        oldest: end(0).unwrap_or(tick),
        newest: end(1).unwrap_or(tick),
        differs_at: status["history"]["differsAt"].as_u64(),
        exact_from: status["history"]["exactFrom"].as_u64().unwrap_or(0),
    })
}

/// What the game says of its history in a status, or that it keeps none. Nothing if there is no status in the answer.
fn parse_measured(state: &Value) -> Option<Option<Measured>> {
    let status = state.get("status").unwrap_or(state);
    parse_history(status)?;
    let history = &status["history"];
    let number = |name: &str| history[name].as_f64().filter(|number| *number >= 0.0);
    let measured = || {
        Some(Measured {
            bytes: number("bytes")? as u64,
            limit: number("limitBytes")? as u64,
            seconds: number("heldSeconds")? as f32,
            mean_ms: number("meanMs")? as f32,
            longest_ms: number("longestMs")? as f32,
        })
    };
    Some(measured())
}

/// `measured` with the longest time of the last seconds, which `known` keeps.
fn with_longest(known: &mut VecDeque<(Instant, f32)>, measured: Measured, now: Instant) -> Measured {
    known.retain(|(at, _)| now.duration_since(*at) < LONGEST_KEPT);
    // Only those can still become the longest that nothing longer came after.
    while known.back().is_some_and(|(_, ms)| *ms <= measured.longest_ms) {
        known.pop_back();
    }
    known.push_back((now, measured.longest_ms));
    Measured { longest_ms: known[0].1, ..measured }
}

/// A `ribbon` answer: `{ "status": {..}, "pressed": [tick], "values": { name: text } }`.
fn parse_ribbon(state: &Value) -> Ribbon {
    Ribbon {
        tick: parse_history(state).map_or(0, |history| history.tick),
        pressed: state["pressed"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_u64)
            .collect(),
        values: state["values"]
            .as_object()
            .into_iter()
            .flatten()
            .filter_map(|(name, value)| Some((name.clone(), value.as_str()?.to_owned())))
            .collect(),
    }
}

/// The rows of a `heatmap` answer: `{ "lines": [{ "path", "line", "executions", "allocations" }] }`
/// with lines that count from one. `None` for the answer to another command.
fn parse_heat(state: &Value) -> Option<Vec<(String, LineHeat)>> {
    let lines = state.get("lines")?.as_array()?;
    Some(
        lines
            .iter()
            .take(MOST_HEAT_LINES)
            .filter_map(|row| {
                let path = row.get("path")?.as_str()?;
                let line = usize::try_from(row.get("line")?.as_u64()?)
                    .ok()?
                    .checked_sub(1)?;
                let count = |name: &str| row.get(name).and_then(Value::as_u64).unwrap_or(0);
                let heat = LineHeat::new(line, count("executions"), count("allocations"));
                (heat.count > 0 || heat.allocations > 0).then(|| (path.to_owned(), heat))
            })
            .collect(),
    )
}

/// Parses off-thread `thread func` / `par map` task spans from a bridge profiler message.
pub(crate) fn parse_worker_tasks(value: &Value) -> Vec<WorkerTaskSpan> {
    let arr = value
        .get("workerTasks")
        .or_else(|| value.get("worker_tasks"))
        .or_else(|| value.get("tasks"))
        .and_then(Value::as_array);
    let Some(items) = arr else {
        return Vec::new();
    };
    items
        .iter()
        .enumerate()
        .filter_map(|(idx, item)| {
            let obj = item.as_object()?;
            let id = obj
                .get("id")
                .and_then(Value::as_u64)
                .unwrap_or(idx as u64 + 1);
            let worker = obj
                .get("worker")
                .or_else(|| obj.get("workerIndex"))
                .or_else(|| obj.get("worker_index"))
                .and_then(Value::as_u64)
                .unwrap_or(0) as usize;
            let name = obj
                .get("name")
                .or_else(|| obj.get("task"))
                .and_then(Value::as_str)
                .unwrap_or("worker_task")
                .to_owned();
            let start_ms = obj
                .get("startMs")
                .or_else(|| obj.get("start_ms"))
                .and_then(Value::as_f64)
                .unwrap_or(0.0) as f32;
            let duration_ms = obj
                .get("durationMs")
                .or_else(|| obj.get("duration_ms"))
                .or_else(|| obj.get("ms"))
                .and_then(Value::as_f64)
                .unwrap_or(0.0)
                .max(0.0) as f32;
            let spawn_tick = obj
                .get("spawnTick")
                .or_else(|| obj.get("spawn_tick"))
                .and_then(Value::as_u64)
                .unwrap_or(0);
            let await_tick = obj
                .get("awaitTick")
                .or_else(|| obj.get("await_tick"))
                .and_then(Value::as_u64)
                .unwrap_or(spawn_tick);
            let spawn_ms = obj
                .get("spawnMs")
                .or_else(|| obj.get("spawn_ms"))
                .and_then(Value::as_f64)
                .map_or(start_ms, |v| v as f32);
            let await_ms = obj
                .get("awaitMs")
                .or_else(|| obj.get("await_ms"))
                .and_then(Value::as_f64)
                .map_or(start_ms + duration_ms, |v| v as f32);
            Some(WorkerTaskSpan {
                id,
                worker: worker.min(31),
                name,
                start_ms,
                duration_ms,
                spawn_tick,
                await_tick,
                spawn_ms,
                await_ms,
            })
        })
        .collect()
}

/// The entities of an `entities` answer as rows of a tree, each with how deep it lies. The children stand below their
/// parent, in the order the game has them.
fn parse_rows(state: &Value) -> Vec<(usize, String, bool)> {
    let all = state["entities"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    let numbers: HashMap<u64, usize> = all
        .iter()
        .enumerate()
        .filter_map(|(at, it)| Some((it["entityId"].as_u64()?, at)))
        .collect();
    let (mut children, mut roots) = (vec![Vec::new(); all.len()], Vec::new());
    for (at, entity) in all.iter().enumerate() {
        match entity["parentId"]
            .as_u64()
            .and_then(|parent| numbers.get(&parent))
        {
            Some(&parent) => children[parent].push(at),
            None => roots.push(at),
        }
    }
    let mut rows = Vec::with_capacity(all.len());
    let mut waiting: Vec<_> = roots.into_iter().rev().map(|at| (at, 0)).collect();
    while let Some((at, depth)) = waiting.pop() {
        let name = all[at]["name"]
            .as_str()
            .filter(|name| !name.is_empty())
            .unwrap_or("(no name)");
        rows.push((depth, name.chars().take(160).collect(), true));
        waiting.extend(children[at].iter().rev().map(|&at| (at, depth + 1)));
    }
    rows
}

/// The entities of an `entities` answer, as id and place in the scene.
fn parse_entities(state: &Value) -> Vec<(u64, Option<String>)> {
    state["entities"]
        .as_array()
        .map(|list| {
            list.iter()
                .filter_map(|entity| {
                    let path = entity["scenePath"].as_str().map(str::to_owned);
                    Some((entity["entityId"].as_u64()?, path))
                })
                .collect()
        })
        .unwrap_or_default()
}

fn parse_trail(trail: &Value) -> Vec<(u32, Vec2, f32)> {
    trail
        .as_array()
        .map(|poses| {
            poses
                .iter()
                .filter_map(|pose| {
                    let number = |key: &str| pose[key].as_f64().map(|v| v as f32);
                    let tick = u32::try_from(pose["tick"].as_u64()?).ok()?;
                    let place = Vec2::new(number("x")?, number("y")?);
                    Some((tick, place, number("rotation").unwrap_or(0.0)))
                })
                .collect()
        })
        .unwrap_or_default()
}

fn parse_picked(state: &Value) -> Option<Picked> {
    let picked = state.get("picked").filter(|picked| !picked.is_null())?;
    let writer = &picked["lastPoseWriter"];
    Some(Picked {
        name: picked["entityName"].as_str().unwrap_or_default().to_owned(),
        scene_path: picked["scenePath"].as_str().map(str::to_owned),
        writer: writer["path"].as_str().and_then(|path| {
            let line = usize::try_from(writer["line"].as_u64()?).ok()?;
            Some((path.to_owned(), line))
        }),
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use horizon::bridge::BridgeConnection;

    use super::*;

    /// What the program of a game is told so that it can get in touch.
    pub(crate) struct WayIn {
        endpoint: String,
        word: String,
    }

    impl WayIn {
        pub(crate) fn of(runtime: &Runtime) -> Self {
            let mut program = horizon_tooling::process::hidden("game");
            runtime.let_in(&mut program);
            let word = program.get_envs().find(|(name, _)| *name == horizon::bridge::WORD_VARIABLE).and_then(|(_, word)| word);
            Self { endpoint: runtime.endpoint().to_owned(), word: word.expect("a word").to_string_lossy().into_owned() }
        }

        /// Connects and says hello, as a game does.
        fn enter(&self) -> BridgeConnection {
            let mut game = horizon::bridge::connect_endpoint(&self.endpoint).expect("the editor listens");
            game.send_json(&json!({ "type": "hello", "protocolVersion": PROTOCOL_VERSION, "word": self.word })).expect("hello");
            game
        }
    }

    /// A game at the other end of the bridge that answers each question about its recording.
    pub(crate) fn fake_game(way: WayIn) -> std::thread::JoinHandle<Vec<Value>> {
        std::thread::spawn(move || {
            let mut game = way.enter();
            let mut status = json!({ "tick": 10, "paused": false, "range": [0, 10] });
            let mut asked = Vec::new();
            while let Ok(Some(message)) = game.read_message() {
                let told = message.to_json();
                let BridgeMessage::TimeTravel { op, args } = message else {
                    if told["type"] == "script_drawings" {
                        asked.push(told);
                    }
                    continue;
                };
                if op == "rewind_to_tick" {
                    status["tick"] = json!(3);
                }
                let state = match op.as_str() {
                    "pick_at" => json!({ "status": status, "picked": {
                        "entityName": "Player",
                        "scenePath": "level/Player",
                        "lastPoseWriter": { "path": "scripts/player.hor", "line": 7 },
                    }}),
                    "preview_replay" => json!({ "status": status,
                        "after": [{ "tick": 4, "x": 1.5, "y": -2.0, "rotation": 0.5 }] }),
                    "ribbon" => {
                        json!({ "status": status, "pressed": [3], "values": { "hp": "4" } })
                    }
                    "load_state" => json!({ "status": status, "note": "It writes no saves now" }),
                    _ => json!({ "status": status }),
                };
                let is_refused = op == "load_state" && !args["keepAs"].is_null();
                asked.push(json!({ "op": op, "args": args }));
                let reply = BridgeMessage::TimeTravelState {
                    ok: !is_refused,
                    state,
                    error: is_refused.then(|| "It can't be kept".into()),
                };
                if game.send(&reply).is_err() {
                    break;
                }
            }
            asked
        })
    }

    /// Spawned things are in it too, and one whose parent the game doesn't tell of stands at the edge.
    #[test]
    fn the_running_game_is_shown_as_a_tree() {
        let state = json!({ "entities": [
            { "entityId": 7, "name": "arm", "parentId": 3 },
            { "entityId": 3, "name": "hero", "parentId": null },
            { "entityId": 9, "name": "shot", "parentId": null, "scenePath": null },
            { "entityId": 8, "name": "hand", "parentId": 7 },
            { "entityId": 4, "name": "hat", "parentId": 3 },
            { "entityId": 5, "name": "", "parentId": 99 },
        ] });
        let rows = parse_rows(&state);
        let seen: Vec<_> = rows
            .iter()
            .map(|(depth, name, _)| (*depth, name.as_str()))
            .collect();
        assert_eq!(
            seen,
            [
                (0, "hero"),
                (1, "arm"),
                (2, "hand"),
                (1, "hat"),
                (0, "shot"),
                (0, "(no name)")
            ]
        );
        assert!(parse_rows(&json!({})).is_empty());
    }

    #[test]
    fn a_game_says_what_its_history_takes() {
        let status = json!({ "tick": 900, "paused": false, "range": [300, 900], "history": {
            "seconds": 30, "heldSeconds": 10.0, "bytes": 1024, "limitBytes": 4096, "ticksPerSecond": 60, "meanMs": 0.5,
            "longestMs": 2.0, "differsAt": null, "exactFrom": 450,
        } });
        let measured = Measured { bytes: 1024, limit: 4096, seconds: 10.0, mean_ms: 0.5, longest_ms: 2.0 };
        assert_eq!(parse_measured(&status), Some(Some(measured)));
        assert_eq!(parse_measured(&json!({ "status": status })), Some(Some(measured)));
        assert_eq!(parse_measured(&json!({ "tick": 9 })), Some(None), "it keeps none");
        assert_eq!(parse_measured(&json!({ "tick": 9, "range": null, "history": null })), Some(None), "it is off");
        let begins = json!({ "tick": 0, "range": [0, 0], "history": {
            "heldSeconds": 0, "bytes": 0, "limitBytes": 4096, "meanMs": 0, "longestMs": 0,
        } });
        assert_eq!(parse_measured(&begins), Some(Some(Measured { limit: 4096, ..Measured::default() })), "it has just begun");
        assert_eq!(parse_measured(&json!({ "lines": [] })), None, "the answer to something else");

        let mut history = parse_history(&status).expect("a history");
        assert_eq!(history, History { tick: 900, oldest: 300, newest: 900, differs_at: None, exact_from: 450 });
        assert_eq!(history.share_of_whole_ticks(), 0.25);
        history.exact_from = 100;
        assert_eq!(history.share_of_whole_ticks(), 0.0, "that has left the history");
        history.differs_at = Some(812);
        assert_eq!(history.share_of_whole_ticks(), 1.0, "no tick can be played again for sure");
    }

    #[test]
    fn the_longest_tick_of_the_last_seconds_is_shown() {
        let (mut known, begin) = (VecDeque::new(), Instant::now());
        let mut shown = |after: u64, ms: f32| {
            let measured = Measured { longest_ms: ms, ..Measured::default() };
            with_longest(&mut known, measured, begin + Duration::from_secs(after)).longest_ms
        };
        assert_eq!([(0, 0.2), (1, 3.0), (2, 0.3), (4, 0.2), (5, 0.1)].map(|(at, ms)| shown(at, ms)), [0.2, 3.0, 3.0, 3.0, 3.0]);
        assert_eq!([(6, 0.1), (7, 0.1), (9, 0.1)].map(|(at, ms)| shown(at, ms)), [0.3, 0.2, 0.1]);
    }

    /// The game can't keep what is going on, so it loads nothing, until it is asked not to keep it.
    #[test]
    fn a_state_that_was_not_loaded_can_be_asked_for_again() {
        let mut runtime = Runtime::listen().expect("a door");
        let game = fake_game(WayIn::of(&runtime));
        let deadline = Instant::now() + Duration::from_secs(20);
        let until = |runtime: &mut Runtime, is_it: &dyn Fn(&Sample, &Runtime) -> bool| {
            while Instant::now() < deadline {
                let sample = runtime.poll();
                if is_it(&sample, runtime) {
                    return sample;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            panic!("the game doesn't answer");
        };
        until(&mut runtime, &|_, runtime| runtime.history().is_some());
        assert!(runtime.load_state("Snapshot 1", Some("Before loading")));
        let sample = until(&mut runtime, &|sample, _| sample.not_loaded.is_some() || sample.told.is_some());
        assert_eq!((sample.not_loaded, sample.told), (Some(("Snapshot 1".into(), "It can't be kept".into())), None));
        assert!(runtime.load_state("Snapshot 1", None));
        let sample = until(&mut runtime, &|sample, _| sample.not_loaded.is_some() || sample.told.is_some());
        assert_eq!((sample.not_loaded, sample.told), (None, Some(("It writes no saves now".into(), false))));
        drop(runtime);
        let _ = game.join();
    }

    /// The game answers nothing here, as one that keeps its own history doesn't answer the question for its state.
    #[test]
    fn a_game_goes_on_when_continue_comes_right_after_a_step() {
        let mut runtime = Runtime::listen().expect("a door");
        let way = WayIn::of(&runtime);
        let game = std::thread::spawn(move || {
            let (mut game, mut told) = (way.enter(), vec![]);
            while told.last() != Some(&BridgeControlAction::Resume)
                && let Ok(Some(message)) = game.read_message()
            {
                if let BridgeMessage::Control { action, .. } = message {
                    told.push(action);
                }
            }
            told
        });
        let deadline = Instant::now() + Duration::from_secs(20);
        while !runtime.connected && Instant::now() < deadline {
            runtime.poll();
            std::thread::sleep(Duration::from_millis(5));
        }
        use BridgeControlAction::{Pause, Resume, Step};
        assert!(runtime.control(Pause) && runtime.step() && runtime.step() && runtime.control(Resume));
        assert_eq!(game.join().expect("the game"), [Pause, Step, Step, Resume]);
    }

    /// It was asked for tick 5 and can only show the whole one before that.
    #[test]
    fn the_mark_goes_to_the_tick_the_game_really_shows() {
        let mut runtime = Runtime::listen().expect("a door");
        let game = fake_game(WayIn::of(&runtime));
        let (mut shown, mut asked) = (vec![], false);
        let deadline = Instant::now() + Duration::from_secs(20);
        while shown.last() != Some(&3) && Instant::now() < deadline {
            shown.extend(runtime.poll().history.map(|history| history.tick));
            asked = asked || runtime.history().is_some() && runtime.rewind_to_tick(5);
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!((shown.last(), runtime.history().map(|history| history.tick)), (Some(&3), Some(3)));
        drop(runtime);
        let _ = game.join();
    }

    #[test]
    fn replay_pick_and_ribbon_go_to_the_game_and_back() {
        let mut runtime = Runtime::listen().expect("a door");
        runtime.set_pinned(["hp"].into_iter());
        let game = fake_game(WayIn::of(&runtime));
        let (mut picked, mut replay, mut ribbon) = (None, None, None);
        let mut asked = false;
        let deadline = Instant::now() + Duration::from_secs(20);
        while (picked.is_none() || replay.is_none() || ribbon.is_none())
            && Instant::now() < deadline
        {
            let sample = runtime.poll();
            // Off from the start, which the game hears once, and on again near the end.
            runtime.show_drawings(picked.is_some() && replay.is_some());
            picked = picked.or(sample.picked);
            replay = replay.or(sample.replay);
            ribbon = ribbon.or(sample.ribbon);
            if !asked && runtime.history().is_some() {
                asked = runtime.pick_at(Vec2::new(12.0, 34.0))
                    && runtime.preview_replay("level/Player", None, &[("jump", "height", 90.0)]);
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        drop(runtime);
        let requests = game.join().expect("the game ends with the link");

        assert_eq!(
            picked,
            Some(Picked {
                name: "Player".into(),
                scene_path: Some("level/Player".into()),
                writer: Some(("scripts/player.hor".into(), 7)),
            })
        );
        assert_eq!(replay, Some(vec![(4, Vec2::new(1.5, -2.0), 0.5)]));
        assert_eq!(
            ribbon,
            Some(Ribbon {
                tick: 10,
                pressed: vec![3],
                values: vec![("hp".into(), "4".into())],
            })
        );
        let args = |op: &str| {
            requests
                .iter()
                .find(|request| request["op"] == op)
                .map(|request| request["args"].clone())
                .unwrap_or_default()
        };
        assert_eq!(args("pick_at"), json!({ "world_x": 12.0, "world_y": 34.0 }));
        assert_eq!(args("preview_replay")["entity"], "level/Player");
        assert_eq!(args("preview_replay")["tick"], 0);
        assert_eq!(args("preview_replay")["overrides"][0]["field"], "height");
        assert_eq!(args("ribbon")["names"], json!(["hp"]));
        let drawings: Vec<_> = requests.iter().filter_map(|request| request["on"].as_bool()).collect();
        assert!(matches!(drawings[..], [false] | [false, true]), "{drawings:?}");
    }

    /// It answers everything with a mistake until it has a scene, takes the first save, refuses the second and takes that
    /// with the third. What came with one save is one text.
    fn starting_game(way: WayIn, scene: std::sync::mpsc::Receiver<()>) -> std::thread::JoinHandle<Vec<String>> {
        std::thread::spawn(move || {
            let mut game = way.enter();
            let (mut has_scene, mut texts) = (false, Vec::new());
            while let Ok(Some(message)) = game.read_message() {
                let BridgeMessage::TimeTravel { op, args } = message else { continue };
                has_scene |= scene.try_recv().is_ok();
                let mut state = json!({ "status": { "tick": 1, "paused": false, "range": [0, 1] } });
                let mut done = None;
                if op == "reload_scripts" {
                    let sources = args["sources"].as_array().expect("scripts");
                    let text = |source: &Value, what: &str| source[what].as_str().expect("a text").to_owned();
                    let said: Vec<_> = sources.iter().map(|source| format!("{} {}", text(source, "path"), text(source, "text"))).collect();
                    texts.push(said.join(", "));
                    let save = texts.len();
                    state["save"] = json!(save);
                    let mut paths: Vec<_> = sources.iter().map(|source| text(source, "path")).collect();
                    if save == 3 {
                        paths.push("A".to_owned());
                    }
                    done = Some(json!({ "type": "reload_result", "requestId": save, "kind": "scripts", "paths": paths,
                        "ok": save != 2, "error": (save == 2).then_some("no") }));
                }
                let error = (!has_scene).then(|| "no active scene".to_owned());
                let sent = game.send(&BridgeMessage::TimeTravelState { ok: has_scene, state, error });
                if sent.is_err() || done.is_some_and(|done| game.send_json(&done).is_err()) {
                    break;
                }
            }
            texts
        })
    }

    #[test]
    fn a_script_that_is_saved_while_the_game_starts_reaches_it() {
        let mut runtime = Runtime::listen().expect("a door");
        let (show, scene) = std::sync::mpsc::channel();
        let game = starting_game(WayIn::of(&runtime), scene);
        let deadline = Instant::now() + Duration::from_secs(20);
        let until = |runtime: &mut Runtime, is_it: &dyn Fn(&Runtime, &[(String, String)]) -> bool| {
            let mut taken = Vec::new();
            while !is_it(runtime, &taken) {
                assert!(Instant::now() < deadline, "the game doesn't answer");
                taken.extend(runtime.poll().taken);
                std::thread::sleep(Duration::from_millis(2));
            }
            taken
        };
        let script = |name: &str, text: &str| (name.to_owned(), text.to_owned());
        // Once before the game is there, and once before it has a scene. Only the newest text counts.
        runtime.reload_scripts(vec![script("A", "first")]);
        until(&mut runtime, &|runtime, _| runtime.connected());
        runtime.reload_scripts(vec![script("A", "second")]);
        for _ in 0..20 {
            assert!(runtime.poll().taken.is_empty());
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(*runtime.trouble(), Trouble::default());
        show.send(()).expect("the game goes on");
        assert_eq!(until(&mut runtime, &|_, taken| !taken.is_empty()), [script("A", "second")]);

        // What the game refused it takes with another one that makes it right.
        runtime.reload_scripts(vec![script("A", "third")]);
        assert!(until(&mut runtime, &|runtime, _| runtime.trouble().refused.is_some()).is_empty());
        runtime.reload_scripts(vec![script("B", "helps")]);
        let taken = until(&mut runtime, &|_, taken| !taken.is_empty());
        assert_eq!(taken, [script("B", "helps"), script("A", "third")]);
        assert_eq!(*runtime.trouble(), Trouble::default());

        // One that got another name comes with the old one gone, in one save.
        let renamed = vec![script("C", "third"), script("A", "")];
        runtime.reload_scripts(renamed.clone());
        assert_eq!(until(&mut runtime, &|_, taken| !taken.is_empty()), renamed);
        drop(runtime);
        assert_eq!(game.join().expect("the game ends"), ["A second", "A third", "B helps", "C third, A "]);
    }

    #[test]
    fn the_newest_save_says_whether_the_game_has_the_scripts() {
        let mut runtime = Runtime::listen().expect("a door");
        let way = WayIn::of(&runtime);
        type Save = (i64, &'static [&'static str], Option<&'static str>);
        let (tell, told) = std::sync::mpsc::channel::<Vec<Save>>();
        let game = std::thread::spawn(move || {
            let mut game = way.enter();
            for saves in told {
                for (save, paths, error) in saves {
                    // One that failed when it came is taken all the same.
                    let ok = error.is_none_or(|error| error.starts_with("script failed: "));
                    let done = json!({ "type": "reload_result", "requestId": save, "kind": "scripts",
                        "paths": paths, "ok": ok, "error": error });
                    game.send_json(&done).expect("a result");
                }
                let end = json!({ "type": "log", "level": "info", "message": "all of them" });
                game.send_json(&end).expect("the end");
            }
        });
        let after = |runtime: &mut Runtime, saves: &[Save]| {
            tell.send(saves.to_vec()).expect("the game listens");
            let until = Instant::now() + Duration::from_secs(20);
            while runtime.poll().logs.is_empty() {
                assert!(Instant::now() < until, "the game says nothing");
                std::thread::sleep(Duration::from_millis(1));
            }
            runtime.trouble().refused.as_ref().map(|refused| (refused.why.clone(), refused.scripts.join(" ")))
        };
        let refused = |why: &str, scripts: &str| Some((why.to_owned(), scripts.to_owned()));
        assert_eq!(after(&mut runtime, &[(1, &["A"], None)]), None);
        assert_eq!(after(&mut runtime, &[(3, &["A"], Some("no")), (2, &["A"], None)]), refused("no", "A"), "2 is older");
        let before = runtime.trouble().clone();
        assert_eq!(after(&mut runtime, &[(3, &["A"], Some("no"))]), refused("no", "A"));
        assert_eq!(*runtime.trouble(), before, "nothing new");
        assert_eq!(after(&mut runtime, &[(4, &["A"], Some("no"))]), refused("no", "A"));
        assert_ne!(*runtime.trouble(), before, "the same mistake was saved again");
        assert_eq!(after(&mut runtime, &[(4, &["A"], Some("still no"))]), refused("still no", "A"));
        assert_eq!(runtime.trouble().says().map(|says| says.0), Some("Running old scripts"));
        assert_eq!(after(&mut runtime, &[(5, &["A"], None), (4, &["A"], Some("late"))]), None);
        assert_eq!(runtime.trouble().says(), None);
        // It has taken these before one of them failed.
        let failed = "script failed: Hero.reload";
        assert_eq!(after(&mut runtime, &[(5, &["A"], Some(failed))]), None);
        assert_eq!(runtime.trouble().failed, Some((failed.to_owned(), vec!["A".to_owned()])));
        assert_eq!(runtime.trouble().says().map(|says| says.0), Some("Script update failed"));

        // The game takes others without the one that is refused, which it still doesn't have.
        assert_eq!(after(&mut runtime, &[(6, &["A"], Some("no"))]), refused("no", "A"));
        assert_eq!(after(&mut runtime, &[(7, &["B, C"], None)]), refused("no", "A"));
        let trouble = Trouble { refused: Some(Refusal { save: 6, why: "no".into(), scripts: vec!["A".into()], settled: vec!["B, C".into()] }), failed: None };
        assert_eq!(*runtime.trouble(), trouble);
        assert_eq!(after(&mut runtime, &[(8, &["A"], None)]), None);
        assert_eq!(after(&mut runtime, &[(9, &["C", "A"], Some("neither"))]), refused("neither", "C A"));
        assert_eq!(after(&mut runtime, &[(10, &["C"], None)]), refused("neither", "A"));
        // What the game refused last goes with it.
        drop(tell);
        game.join().expect("the game ends");
        let until = Instant::now() + Duration::from_secs(20);
        while runtime.trouble().refused.is_some() {
            assert!(Instant::now() < until, "the game is gone");
            runtime.poll();
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    #[test]
    fn game_heat_lines_count_from_zero() {
        let heat = parse_heat(&json!({
            "status": { "tick": 9 },
            "lines": [
                { "path": "scripts/player.hor", "line": 12, "executions": 40, "allocations": 2 },
                { "path": "scripts/player.hor", "line": 13, "executions": 0, "allocations": 0 },
                { "path": "scripts/player.hor", "line": 0, "executions": 5 },
                { "line": 3, "executions": 5 }
            ]
        }));
        assert_eq!(
            heat,
            Some(vec![(
                "scripts/player.hor".to_owned(),
                LineHeat::new(11, 40, 2)
            )])
        );
        assert_eq!(parse_heat(&json!({ "tick": 9, "paused": true })), None);
    }

    #[test]
    fn parses_worker_task_spans_for_profiler_lanes() {
        let payload = json!({
            "type": "profiler_frame",
            "workerCount": 4,
            "workerTasks": [
                {
                    "id": 7,
                    "worker": 1,
                    "name": "generate_chunk",
                    "startMs": 2.5,
                    "durationMs": 3.4,
                    "spawnTick": 42,
                    "awaitTick": 43,
                    "spawnMs": 1.2,
                    "awaitMs": 6.4
                },
                {
                    "id": 8,
                    "worker_index": 0,
                    "task": "par_map_heights",
                    "start_ms": 4.0,
                    "duration_ms": 1.8,
                    "spawn_tick": 42,
                    "await_tick": 42
                }
            ]
        });
        let tasks = parse_worker_tasks(&payload);
        assert_eq!(tasks.len(), 2);
        assert_eq!(tasks[0].id, 7);
        assert_eq!(tasks[0].worker, 1);
        assert_eq!(tasks[0].name, "generate_chunk");
        assert_eq!(tasks[0].spawn_tick, 42);
        assert_eq!(tasks[0].await_tick, 43);
        assert!((tasks[0].duration_ms - 3.4).abs() < 0.001);
        assert_eq!(tasks[1].worker, 0);
        assert_eq!(tasks[1].name, "par_map_heights");
        assert!((tasks[1].await_ms - 5.8).abs() < 0.001);
    }
}
