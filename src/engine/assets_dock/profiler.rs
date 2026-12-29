//! The tab Profiler: where the time of a frame goes, in a lane for the simulation, one for the renderer and one for each worker.

use horizon::bridge::{CellMetrics, Metrics};
use horizon_ui::controls::Tool;
use horizon_ui::look::{Family, Ink};
use horizon_ui::time_lanes::{Lane, Limit, Stretch, TimeLanes, tone_of_frame};
use horizon_ui::view::Parts;
use horizon_ui::theme::Tone;

use super::super::runtime::WorkerTaskSpan;
use super::AssetsDock;
use super::super::publish::bytes;
use crate::words::counted;

const FRAME: &str = "frame";
const LANES: &str = "lanes";
/// How much time is as wide as the lanes.
const SCALE_MS: f32 = 25.0;
/// The time of a frame at 120 and at 60 frames a second.
const BUDGETS: [(f32, &str); 2] = [(1000.0 / 120.0, "8.3 ms, 120 FPS"), (1000.0 / 60.0, "16.7 ms, 60 FPS")];
/// The narrowest that a task and a pass of the renderer are drawn, so that they can be found.
const TASK: f32 = 28.0;
const PASS: f32 = 24.0;
const MOST_PASSES: usize = 6;
/// So many lanes for workers are there before one of them has done anything.
const WORKERS: usize = 2;
/// How often the time of the editor's own frames is said anew, in seconds.
const SAID: f32 = 0.5;

/// What is known about the last frame.
#[derive(Default)]
pub(super) struct FrameTimes {
    pub metrics: Option<Metrics>,
    pub workers: usize,
    pub tasks: Vec<WorkerTaskSpan>,
    /// How long a frame of the editor takes, and what was last said of it.
    editor: f32,
    said: f32,
    since: f32,
}

impl FrameTimes {
    /// Whether the time of the editor's frames is worth saying again.
    pub fn is_other(&mut self, dt: f32) -> bool {
        self.since += dt;
        let tenths = |ms: f32| (ms * 10.0).round();
        if self.metrics.is_some() || self.since < SAID || tenths(self.editor) == tenths(self.said) {
            return false;
        }
        (self.said, self.since) = (self.editor, 0.0);
        true
    }

    /// Whose last frame it was, and how long that took.
    fn last(&self) -> (&'static str, f32) {
        self.metrics.as_ref().map_or(("Editor", self.said), |told| ("Game", told.frame_time_ms as f32))
    }

    fn lanes(&self) -> Vec<Lane> {
        let mut game = Lane::new("Simulation");
        let mut renderer = Lane::new("Renderer");
        if let Some(metrics) = &self.metrics {
            let whole = |ms: f64, family, says: String| Stretch {
                long: ms as f32,
                ink: Ink::Kind(family),
                tip: says.clone(),
                says,
                ..Stretch::default()
            };
            game.stretches.extend(metrics.cpu_frame_ms.map(|ms| whole(ms, Family::Script, format!("{ms:.2} ms, input, physics and scripts"))));
            let passes = metrics.gpu_passes.as_ref().and_then(|passes| passes.as_array()).filter(|passes| !passes.is_empty());
            if let Some(passes) = passes {
                let mut from = 0.0;
                for pass in passes.iter().take(MOST_PASSES) {
                    let name = pass["name"].as_str().unwrap_or("GPU pass");
                    let ms = pass["milliseconds"].as_f64().unwrap_or(0.0);
                    let stretch = whole(ms, Family::Weather, format!("{name} {ms:.1} ms"));
                    renderer.stretches.push(Stretch { from, least: PASS, ..stretch });
                    from += ms as f32;
                }
            } else {
                renderer.stretches.extend(metrics.gpu_frame_ms.map(|ms| whole(ms, Family::Weather, format!("{ms:.2} ms on the GPU"))));
            }
        } else {
            game.empty = "Not running".to_owned();
        }
        let count = self.tasks.iter().map(|task| task.worker + 1).fold(self.workers.max(WORKERS), usize::max);
        let mut lanes = vec![game, renderer];
        lanes.extend((1..=count).map(|number| Lane::new(format!("Worker {number}"))));
        for task in &self.tasks {
            lanes[2 + task.worker].stretches.push(Stretch {
                from: task.start_ms,
                long: task.duration_ms,
                ink: Ink::Kind(Family::Motion),
                says: format!("{} {:.1} ms", task.name, task.duration_ms),
                tip: told(task),
                least: TASK,
                begun: Some([task.spawn_ms, task.await_ms]),
            });
        }
        for lane in &mut lanes[2..] {
            lane.stretches.sort_by(|one, other| one.from.total_cmp(&other.from));
        }
        lanes
    }
}

fn told(task: &WorkerTaskSpan) -> String {
    format!(
        "{}, task {}\n{:.2} ms on worker {}\nSpawned in tick {}, awaited in tick {}",
        task.name,
        task.id,
        task.duration_ms,
        task.worker + 1,
        task.spawn_tick,
        task.await_tick
    )
}

/// How much of a large scene the game has loaded.
fn cells(told: CellMetrics) -> Tool {
    let memory = told.main_bytes + told.gpu_bytes;
    let mut says = format!("{} loaded, {}", counted(told.loaded, "cell"), bytes(memory));
    if told.waiting > 0 {
        says += &format!(", {} waiting", told.waiting);
    }
    if told.failed > 0 {
        says += &format!(", {} failed", told.failed);
    }
    let tip = format!(
        "{} of main memory, {} of GPU memory\n{:.2} ms on the main thread in the last frame",
        bytes(told.main_bytes),
        bytes(told.gpu_bytes),
        told.main_us as f32 / 1000.0
    );
    let tone = if told.failed > 0 { Tone::Danger } else { Tone::default() };
    Tool::words(says).with_tip(tip).with_tone(tone)
}

impl AssetsDock {
    /// How long a frame of the editor takes, which is said while no game runs.
    pub fn tell_frame(&self, ms: f32) {
        self.times.borrow_mut().editor = ms;
    }

    pub(super) fn profiler(&self, parts: &mut Parts<'_>) {
        let times = self.times.borrow();
        let (whose, ms) = times.last();
        let time = Tool::words(format!("{ms:.1} ms")).with_tone(tone_of_frame(ms, BUDGETS[1].0).unwrap_or_default());
        parts.along();
        let mut tools = vec![Tool::words(whose), time];
        tools.extend(times.metrics.as_ref().and_then(|told| told.cells).map(cells));
        parts.tools(FRAME, tools);
        parts.below();
        let limits = || BUDGETS.map(|(at, says)| Limit { at, says: says.to_owned() }).to_vec();
        parts.own(LANES, None, || TimeLanes::new(SCALE_MS).with_limits(limits()), |lanes| lanes.set_lanes(times.lanes()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn task(worker: usize, start_ms: f32) -> WorkerTaskSpan {
        WorkerTaskSpan {
            id: 1,
            worker,
            name: "Paths".into(),
            start_ms,
            duration_ms: 2.0,
            spawn_tick: 3,
            await_tick: 4,
            spawn_ms: 0.5,
            await_ms: 6.0,
        }
    }

    #[test]
    fn each_worker_has_a_lane_and_the_passes_follow_each_other() {
        let mut times = FrameTimes::default();
        assert_eq!(times.lanes().len(), 2 + WORKERS);
        assert_eq!(times.lanes()[0].empty, "Not running");
        times.tasks = vec![task(3, 4.0), task(3, 1.0)];
        let passes = [("Shadows", 1.5), ("Light", 2.0)].map(|(name, ms)| serde_json::json!({ "name": name, "milliseconds": ms }));
        times.metrics = serde_json::from_value(serde_json::json!({ "cpuFrameMs": 3.0, "gpuPasses": passes })).ok();
        let lanes = times.lanes();
        assert_eq!(lanes.len(), 2 + 4);
        let from = |lane: usize| lanes[lane].stretches.iter().map(|stretch| stretch.from).collect::<Vec<_>>();
        assert_eq!((from(0), from(1), from(5)), (vec![0.0], vec![0.0, 1.5], vec![1.0, 4.0]));
    }

    #[test]
    fn a_large_scene_says_how_much_of_it_is_loaded() {
        let told = CellMetrics { loaded: 67, main_bytes: 3 << 20, gpu_bytes: 1 << 20, ..CellMetrics::default() };
        assert_eq!(cells(told).text, "67 cells loaded, 4.0 MB");
        assert_eq!(cells(CellMetrics { loaded: 1, waiting: 2, failed: 1, ..told }).text, "1 cell loaded, 4.0 MB, 2 waiting, 1 failed");
    }

    /// Without a game nothing changes in the panel by itself, and it isn't drawn for the time of its own drawing.
    #[test]
    fn the_editors_own_time_is_said_twice_a_second_at_most() {
        let mut times = FrameTimes { editor: 7.0, ..FrameTimes::default() };
        assert!(times.is_other(0.6));
        times.editor = 9.0;
        assert!(!times.is_other(0.2));
        assert!(times.is_other(0.4));
        assert!(!times.is_other(5.0), "nothing else to say");
    }
}
