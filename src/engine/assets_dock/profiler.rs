//! The tab Profiler: where the time of a frame goes, in a lane for the simulation, one for the renderer and one for each worker.

use glam::Vec2;
use horizon_core::{Color, Rect};
use horizon_graphics::Canvas;
use horizon_ui::Paint;

use super::super::runtime::WorkerTaskSpan;
use super::super::{Hit, Region};
use super::{Around, AssetsDock};
use horizon_ui::look::parts;
use horizon_ui::look::{Family, OFF, Rows, corner, line, space, text};

/// The names of the lanes, and how much time is as wide as the rest.
const NAMES: f32 = 120.0;
const SCALE_MS: f32 = 25.0;
/// The time of a frame at 120 and at 60 frames a second.
const BUDGETS: [(f32, &str); 2] = [(1000.0 / 120.0, "8.3 ms, 120 FPS"), (1000.0 / 60.0, "16.7 ms, 60 FPS")];
/// The narrowest that a task and a pass of the renderer are drawn, so that they can be found.
const TASK: f32 = 28.0;
const PASS: f32 = 24.0;
const MOST_PASSES: usize = 6;

/// The line with the times above, the simulation and the renderer.
const FIRST: usize = 3;

impl AssetsDock {
    fn lanes_of_workers(&self) -> usize {
        self.worker_tasks.iter().map(|task| task.worker + 1).fold(self.worker_count, usize::max).max(2)
    }

    pub(super) fn profiler_overflow(&self, rows: Rows, body: f32) -> f32 {
        ((FIRST + self.lanes_of_workers()) as f32 * rows.field - body).max(0.0)
    }

    /// The time of the last frame at the right of the tabs.
    pub(super) fn paint_profiler_tools(&self, ctx: &mut Paint<'_>, area: Rect, around: &Around<'_>) {
        let (t, font) = (ctx.theme, ctx.font);
        let (whose, ms) = self.metrics.as_ref().map_or(("Editor", around.frame_ms), |told| ("Game", told.frame_time_ms as f32));
        let ink = match ms {
            ms if ms <= BUDGETS[1].0 + 0.5 => t.ink(),
            ms if ms <= BUDGETS[1].0 * 2.0 => t.held(),
            _ => t.wrong(),
        };
        let x = parts::word_at_end(ctx.canvas, parts::bold(), area, &format!("{ms:.1} ms"), text::NAME, ink);
        let rest = Rect::new(area.x, area.y, (x - space::INNER - area.x).max(0.0), area.height);
        parts::word_at_end(ctx.canvas, font, rest, whose, text::NAME, t.quiet());
    }

    pub(super) fn paint_profiler(&self, ctx: &mut Paint<'_>, body: Rect, hits: &mut Vec<Region>) {
        let (t, font) = (ctx.theme, ctx.font);
        let high = t.rows().field;
        let top = body.y - self.offset.min(self.profiler_overflow(t.rows(), body.height));
        let lanes = Rect::new(body.x + NAMES, body.y, (body.width - NAMES).max(0.0), body.height);
        let at_time = |ms: f32| lanes.x + lanes.width * (ms / SCALE_MS).clamp(0.0, 1.0);
        let lane = |at: usize| Rect::new(lanes.x, top + at as f32 * high + line::THIN, lanes.width, high - line::MARK);
        ctx.canvas.clipped(body, |canvas| {
            for (at, name) in ["Simulation".to_owned(), "Renderer".to_owned()]
                .into_iter()
                .chain((1..=self.lanes_of_workers()).map(|number| format!("Worker {number}")))
                .enumerate()
            {
                let track = lane(at + 1);
                parts::word(canvas, font, Rect::new(body.x, track.y, NAMES - space::INNER, track.height), &name, text::SIDE, t.quiet());
                canvas.rounded_rect(track, corner::FIELD, t.field());
            }
            for (ms, name) in BUDGETS {
                let x = at_time(ms);
                canvas.line(Vec2::new(x, lane(1).y), Vec2::new(x, body.bottom()), line::THIN, t.quiet().with_alpha(OFF));
                parts::word(canvas, font, Rect::new(x, lane(0).y, lanes.right() - x, high), name, text::SMALL, t.quiet());
            }
            let bar = |canvas: &mut Canvas, area: Rect, ink: Color, said: &str| parts::stretch(canvas, font, t, area, ink, said);
            let from_zero = |track: Rect, ms: f64| Rect::new(track.x, track.y, (at_time(ms as f32) - track.x).max(line::MARK), track.height);
            let (simulation, renderer) = (lane(1), lane(2));
            let Some(metrics) = &self.metrics else {
                let words = Rect::new(simulation.x + space::INNER, simulation.y, simulation.width - space::INNER, simulation.height);
                parts::word(canvas, font, words, "Press Play to see where the time of a frame goes", text::SMALL, t.quiet());
                return;
            };
            if let Some(ms) = metrics.cpu_frame_ms {
                let said = format!("{ms:.2} ms, input, physics and scripts");
                bar(canvas, from_zero(simulation, ms), t.kind(Family::Script), &said);
            }
            let passes = metrics.gpu_passes.as_ref().and_then(|passes| passes.as_array()).filter(|passes| !passes.is_empty());
            if let Some(passes) = passes {
                let mut x = renderer.x;
                for pass in passes.iter().take(MOST_PASSES) {
                    let name = pass["name"].as_str().unwrap_or("GPU pass");
                    let ms = pass["ms"].as_f64().or_else(|| pass["durationMs"].as_f64()).unwrap_or(0.0);
                    let wide = (lanes.width * ms as f32 / SCALE_MS).max(PASS).min(renderer.right() - x);
                    if wide <= line::MARK {
                        break;
                    }
                    bar(canvas, Rect::new(x, renderer.y, wide, renderer.height), t.kind(Family::Weather), &format!("{name} {ms:.1} ms"));
                    x += wide + line::MARK;
                }
            } else if let Some(ms) = metrics.gpu_frame_ms {
                bar(canvas, from_zero(renderer, ms), t.kind(Family::Weather), &format!("{ms:.2} ms on the GPU"));
            }
            for task in &self.worker_tasks {
                let track = lane(FIRST + task.worker);
                let from = at_time(task.start_ms);
                let wide = (lanes.width * (task.duration_ms / SCALE_MS)).max(TASK).min(lanes.right() - from);
                if wide < line::MARK {
                    continue;
                }
                let area = Rect::new(from, track.y, wide, track.height);
                let ink = t.kind(Family::Motion);
                wires(canvas, area, simulation.bottom(), at_time(task.spawn_ms), at_time(task.await_ms), ink);
                bar(canvas, area, ink, &format!("{} {:.1} ms", task.name, task.duration_ms));
                if let Some(visible) = area.intersection(body) {
                    hits.push(Region::new(visible, Hit::ProfilerHint, told(task)));
                }
            }
        });
    }
}

fn told(task: &WorkerTaskSpan) -> String {
    format!(
        "{}, task {}\n{:.2} ms on worker {}\nStarted in tick {}, waited for in tick {}",
        task.name,
        task.id,
        task.duration_ms,
        task.worker + 1,
        task.spawn_tick,
        task.await_tick
    )
}

/// From the place in the simulation that started a task to it, and from its end to where it is waited for.
fn wires(canvas: &mut Canvas, task: Rect, simulation: f32, starts: f32, waits: f32, ink: Color) {
    let y = task.center().y;
    let soft = ink.with_alpha(OFF);
    canvas.line(Vec2::new(starts, simulation), Vec2::new(starts, y), line::THIN, soft);
    canvas.line(Vec2::new(starts, y), Vec2::new(task.x, y), line::THIN, soft);
    canvas.circle(Vec2::new(starts, simulation), line::MARK, ink);
    canvas.line(Vec2::new(task.right(), y), Vec2::new(waits, y), line::THIN, soft);
    canvas.line(Vec2::new(waits, y), Vec2::new(waits, simulation), line::THIN, soft);
    for side in [-space::TIGHT, space::TIGHT] {
        canvas.line(Vec2::new(waits + side, simulation + space::TIGHT), Vec2::new(waits, simulation), line::THIN, ink);
    }
}
