//! The existing Horizon editor bridge, scoped to one preview process.

use std::collections::VecDeque;
use std::io;
use std::net::{Shutdown, TcpListener};
use std::time::{Duration, Instant};

use horizon::bridge::{
    BridgeConnection, BridgeControlAction, BridgeMessage, HelloAck, MemoryLink, Metrics,
    PROTOCOL_VERSION, PumpHandle, spawn_pump,
};
use horizon_ui::LineHeat;
use serde_json::{Value, json};

/// One off-thread `thread func` or `par for` task span reported by the runtime profiler.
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
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct History {
    pub tick: u64,
    pub oldest: u64,
    pub newest: u64,
}

#[derive(Default)]
pub(crate) struct Sample {
    pub rows: Option<Vec<(usize, String, bool)>>,
    pub metrics: Option<Metrics>,
    pub worker_count: Option<usize>,
    pub worker_tasks: Option<Vec<WorkerTaskSpan>>,
    pub logs: Vec<(String, bool)>,
    pub paused: Option<bool>,
    /// How often the lines of the game's scripts ran, with the path the game knows each script
    /// by. The lines count from zero, like the editor's.
    pub heat: Option<Vec<(String, LineHeat)>>,
    /// Given when it changed.
    pub history: Option<History>,
    /// What differs now from when the preview was first seen, as the bridge lists it.
    pub changes: Option<Value>,
}

/// How often the line heat is asked for while the game runs.
const HEAT_EVERY: Duration = Duration::from_secs(1);
/// How long to wait after the game said that it has no line heat (no scripts, an older player).
const HEAT_RETRY: Duration = Duration::from_secs(10);
/// The most lines of heat taken from one answer.
const MOST_HEAT_LINES: usize = 100_000;
/// How often the live entities and the tick are asked for.
const LIVE_EVERY: Duration = Duration::from_millis(100);

pub(crate) struct Runtime {
    listener: TcpListener,
    connection: Option<(MemoryLink, PumpHandle)>,
    connected: bool,
    refresh: Instant,
    checkpoints: VecDeque<Value>,
    pending_step: Option<(i64, Instant)>,
    request: i64,
    /// When the line heat is asked for next.
    heat_due: Instant,
    live_due: Instant,
    /// Not asked for the tick again before this, after the game said that it keeps none.
    status_due: Instant,
    history: Option<History>,
    /// The game is held by its time-travel ring, which its own resume has to let go.
    rewound: bool,
    /// The time-travel messages not answered yet, oldest first: whether the user asked.
    asked: VecDeque<bool>,
}

impl Runtime {
    pub fn listen() -> io::Result<Self> {
        let listener = TcpListener::bind(("127.0.0.1", 0))?;
        listener.set_nonblocking(true)?;
        Ok(Self {
            listener,
            connection: None,
            connected: false,
            refresh: Instant::now(),
            checkpoints: VecDeque::new(),
            pending_step: None,
            request: 0,
            heat_due: Instant::now(),
            live_due: Instant::now(),
            status_due: Instant::now(),
            history: None,
            rewound: false,
            asked: VecDeque::with_capacity(64),
        })
    }

    pub fn endpoint(&self) -> io::Result<String> {
        Ok(format!("tcp:{}", self.listener.local_addr()?))
    }

    fn accept(&mut self) -> io::Result<()> {
        let (stream, _) = self.listener.accept()?;
        stream.set_nonblocking(false)?;
        stream.set_nodelay(true)?;
        let read = stream.try_clone()?;
        let shutdown = stream.try_clone()?;
        let connection = BridgeConnection::from_halves(read, stream).with_closer(move || {
            let _ = shutdown.shutdown(Shutdown::Both);
        });
        self.connection = Some(spawn_pump(connection)?);
        Ok(())
    }

    pub fn send(&mut self, message: &BridgeMessage) -> bool {
        self.connection
            .as_mut()
            .is_some_and(|(link, _)| link.send(message).is_ok())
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
            self.travel("resume", Value::Null, false);
        }
        self.connected
            && self.send(&BridgeMessage::Control {
                action,
                value: None,
            })
    }

    /// Sends a time-travel command and remembers whether its failure is worth telling.
    fn travel(&mut self, op: &str, args: Value, asked: bool) -> bool {
        let sent = self.send(&BridgeMessage::TimeTravel {
            op: op.to_owned(),
            args,
        });
        if sent {
            if self.asked.len() == 64 {
                self.asked.pop_front();
            }
            self.asked.push_back(asked);
        }
        sent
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
            self.travel("pause", Value::Null, false);
            self.rewound = true;
        }
        self.heat_due = Instant::now();
        let sent = self.travel("rewind_to_tick", json!({ "tick": tick }), true);
        if sent {
            // Shown at once; the next status corrects it when the game refused.
            self.history = Some(History { tick, ..history });
        }
        sent
    }

    pub fn step(&mut self) -> bool {
        if !self.connected {
            return false;
        }
        if self.rewound {
            self.heat_due = Instant::now();
            return self.travel("step", Value::Null, true);
        }
        if self.pending_step.is_some() {
            return true;
        }
        self.request += 1;
        let request = self.request;
        if self.send(&BridgeMessage::CaptureStateSnapshot {
            request_id: Some(request),
        }) {
            self.pending_step = Some((request, Instant::now()));
            true
        } else {
            false
        }
    }

    pub fn back(&mut self) -> bool {
        if !self.connected || self.pending_step.is_some() {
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
            if let Err(error) = self.accept()
                && error.kind() != io::ErrorKind::WouldBlock
            {
                sample.logs.push((format!("Engine bridge: {error}"), true));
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
                self.pending_step = None;
                self.checkpoints.clear();
                self.history = None;
                self.rewound = false;
                self.asked.clear();
                sample.rows = Some(Vec::new());
            }
        }
        for message in messages {
            if !self.connected && !matches!(message, BridgeMessage::Hello(_)) {
                continue;
            }
            match message {
                BridgeMessage::Hello(hello) => {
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
                        self.refresh = Instant::now() - Duration::from_secs(1);
                    }
                }
                BridgeMessage::State(state) => sample.paused = Some(state.paused),
                BridgeMessage::TimeTravelState { ok, state, error } => {
                    let asked = self.asked.pop_front().unwrap_or(false);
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
                        if asked {
                            let why = error.unwrap_or_else(|| "The game could not rewind".into());
                            sample.logs.push((why, true));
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
                BridgeMessage::Other(value) if value["type"] == "scene_tree" => {
                    let mut rows = Vec::new();
                    tree(&value["root"], 0, &mut rows);
                    sample.rows = Some(rows);
                }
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
                BridgeMessage::StateSnapshot {
                    request_id,
                    mut snapshot,
                } if self
                    .pending_step
                    .is_some_and(|(id, _)| Some(id) == request_id) =>
                {
                    self.pending_step = None;
                    // Base bridge snapshots carry pause/timing state alone. Only keep a
                    // checkpoint when the game supplied simulation state of its own.
                    if snapshot.get("game").is_some() {
                        snapshot["paused"] = json!(true);
                        if self.checkpoints.len() == 24 {
                            self.checkpoints.pop_front();
                        }
                        self.checkpoints.push_back(snapshot);
                    }
                    self.control(BridgeControlAction::Step);
                }
                BridgeMessage::StateRestored {
                    ok: false, error, ..
                } => {
                    sample.logs.push((
                        error.unwrap_or_else(|| "Could not restore the preview checkpoint".into()),
                        true,
                    ));
                }
                _ => {}
            }
        }
        if self
            .pending_step
            .is_some_and(|(_, at)| at.elapsed() > Duration::from_secs(2))
        {
            self.pending_step = None;
            self.control(BridgeControlAction::Step);
        }
        if self.connected && self.refresh.elapsed() >= Duration::from_millis(500) {
            self.refresh = Instant::now();
            self.send(&BridgeMessage::Other(json!({ "type": "get_scene_tree" })));
            self.send(&BridgeMessage::GetMetrics {
                request_id: None,
                gpu_passes: true,
            });
        }
        if self.connected && Instant::now() >= self.heat_due {
            self.heat_due = Instant::now() + HEAT_EVERY;
            self.travel("heatmap", Value::Null, false);
        }
        if self.connected && Instant::now() >= self.live_due {
            self.live_due = Instant::now() + LIVE_EVERY;
            self.send(&BridgeMessage::GetRuntimeChanges);
            if Instant::now() >= self.status_due {
                self.travel("status", Value::Null, false);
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
    })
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

fn tree(node: &Value, depth: usize, rows: &mut Vec<(usize, String, bool)>) {
    if depth > 64 || rows.len() >= 2048 {
        return;
    }
    if let Some(name) = node.get("name").and_then(Value::as_str) {
        rows.push((
            depth,
            name.chars().take(160).collect(),
            node["enabled"].as_bool().unwrap_or(true),
        ));
    }
    if let Some(children) = node["children"].as_array() {
        for child in children {
            tree(child, depth + 1, rows);
        }
    }
}

/// Parses off-thread `thread func` / `par for` task spans from a bridge profiler message.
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

#[cfg(test)]
mod tests {
    use super::*;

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
                    "task": "par_for_heights",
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
        assert_eq!(tasks[1].name, "par_for_heights");
        assert!((tasks[1].await_ms - 5.8).abs() < 0.001);
    }
}
