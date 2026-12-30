//! Whole-terrain erosion works on snapshots. A worker changes the document once, after a result was accepted.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, mpsc};

use horizon::scene::World;
use horizon::terrain::{Heights, Patch, Shape};
use horizon_ui::EventCtx;

use super::{Lies, take_up, whole_shape};
use crate::engine::{EngineWorkspaceView, document::{Document, Stroke, next_revision}, lands::Sculpted};

#[derive(Default)]
struct Status {
    progress: AtomicU32,
    cancelled: AtomicBool,
}

pub(in crate::engine) struct Erosion {
    status: Arc<Status>,
    answer: mpsc::Receiver<Option<(Heights, Patch)>>,
    document: PathBuf,
    state: u64,
    path: String,
}

impl Drop for Erosion {
    fn drop(&mut self) {
        self.status.cancelled.store(true, Ordering::Relaxed);
    }
}

impl Erosion {
    pub fn start(document: &mut Document, root: &Path, world: &World, lies: Lies, shape: Shape) -> Result<Self, String> {
        let (path, layer) = take_up(document, root, world, &lies)?;
        let mut raw = document.lands.get(&path).ok_or("The terrain has no height data.")?.heights.clone();
        let (send, answer) = mpsc::channel();
        let status = Arc::new(Status::default());
        let worker = status.clone();
        std::thread::Builder::new().name("terrain-erosion".into()).spawn(move || {
            let mut progress = |at: f32| {
                worker.progress.store((at * 90.0).round() as u32, Ordering::Relaxed);
                !worker.cancelled.load(Ordering::Relaxed)
            };
            let patch = match layer {
                Some(mut layer) => whole_shape(&mut layer.surface, &lies, shape, &mut progress).and_then(|patch| {
                    layer.show(&mut raw, patch.area());
                    raw.patch(&layer.raw_before, patch.area())
                }),
                None => whole_shape(&mut raw, &lies, shape, &mut progress),
            };
            worker.progress.store(100, Ordering::Relaxed);
            if !worker.cancelled.load(Ordering::Relaxed) {
                let _ = send.send(patch.map(|patch| (raw, patch)));
            }
        }).map_err(|why| format!("Can't start erosion: {why}"))?;
        Ok(Self { status, answer, document: document.path.clone(), state: document.state(), path })
    }

    pub fn progress(&self) -> f32 {
        self.status.progress.load(Ordering::Relaxed) as f32 / 100.0
    }
}

impl EngineWorkspaceView {
    pub(in crate::engine) fn cancel_erosion(&mut self) {
        if let Some(view) = self.view3d.get_mut() {
            view.brush.erosion = None;
        }
    }

    pub(in crate::engine) fn tick_erosion(&mut self, ctx: &mut EventCtx) {
        let Some(view) = self.view3d.get_mut() else { return };
        let Some(job) = &view.brush.erosion else { return };
        let result = match job.answer.try_recv() {
            Err(mpsc::TryRecvError::Empty) => {
                ctx.redraw();
                ctx.redraw_after(0.05);
                return;
            }
            result => result,
        };
        let job = view.brush.erosion.take().unwrap();
        ctx.redraw();
        let Ok(Some((raw, patch))) = result else {
            if result.is_err() { self.push_console("The terrain erosion worker stopped before completing.".into(), true); }
            else { self.push_console("The terrain has no slopes affected by these settings.".into(), false); }
            return;
        };
        let Some(document) = self.document.as_mut().filter(|document| document.path == job.document && document.state() == job.state) else {
            self.push_console("The scene changed while erosion ran. The result was discarded.".into(), false);
            return;
        };
        let before = document.source.clone();
        let path = job.path.clone();
        document.lands.change(&path, next_revision(), |heights| {
            *heights = raw;
            patch.area()
        });
        document.finish_stroke(before, Stroke::Sculpted(Arc::new(Sculpted { path, patch })));
    }
}
