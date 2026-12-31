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
    shown: u32,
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
        Ok(Self { status, shown: 0, answer, document: document.path.clone(), state: document.state(), path })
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
        let Some(job) = &mut view.brush.erosion else { return };
        let result = match job.answer.try_recv() {
            Err(mpsc::TryRecvError::Empty) => {
                let percent = job.status.progress.load(Ordering::Relaxed);
                if percent != job.shown {
                    job.shown = percent;
                    ctx.redraw();
                }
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

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use glam::{IVec2, Vec2};
    use horizon::components3d::Terrain3D;
    use horizon::terrain::Area;
    use horizon_core::Rect;
    use horizon_input::InputState;
    use horizon_ui::{Ui, WidgetId};

    use super::*;
    use crate::engine::sculpt3d::layers;
    use crate::engine::viewport3d::Viewport3D;

    const SCENE: &str = "scene 3d\nentity Land {\n    Terrain3D ground { size: (16, 16), cell: 1, heights: \"terrain/Base\" },\n}\n";

    fn setup_steep_terrain() -> (tempfile::TempDir, Ui, WidgetId, String, Lies) {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path();
        let scene = root.join("Yard.scene.hor");
        std::fs::write(&scene, SCENE).unwrap();
        let mut document = Document::parse(scene.clone(), SCENE.into()).unwrap();
        let mut base = Heights::new(1.0);
        let area = Area::new(IVec2::splat(-8), IVec2::splat(9));
        let mut values = Vec::with_capacity((area.size().x * area.size().y) as usize);
        for z in area.min.y..area.max.y {
            for x in area.min.x..area.max.x {
                let r = ((x * x + z * z) as f32).sqrt();
                values.push((12.0 - r * 2.5).max(0.0));
            }
        }
        base.write(area, &values);
        document.lands.open("terrain/Base", root.join("terrain/Base"), base.clone(), Some(base), next_revision());

        let mut view = EngineWorkspaceView::new();
        view.project = Some(root.to_owned());
        view.document = Some(document);
        let library = view.library_3d(root);
        let mut viewport = Viewport3D::new(library, &scene);
        viewport.read_now(view.document.as_ref().unwrap());
        view.document.as_ref().unwrap().lands.show(&mut viewport.scene.world);
        let id = viewport.scene.id_of(0).unwrap();
        let terrain = viewport.scene.world.get::<Terrain3D>(id).unwrap();
        let place = viewport.scene.world.world_matrix(id).unwrap();
        let lies = Lies::of(&viewport.scene.world, id, terrain, place).unwrap();
        *view.view3d.get_mut() = Some(Box::new(viewport));
        view.select(Some(0));

        let mut ui = Ui::new();
        let widget = ui.add(view);
        ui.style_mut(widget).unwrap().size = Vec2::new(1000.0, 600.0);
        (folder, ui, widget, "terrain/Base".to_owned(), lies)
    }

    fn run_until_done(ui: &mut Ui, widget: WidgetId) {
        let bounds = Rect::new(0.0, 0.0, 1000.0, 600.0);
        let until = Instant::now() + Duration::from_secs(20);
        loop {
            ui.update(&InputState::default(), bounds, 1.0 / 60.0);
            if ui.get::<EngineWorkspaceView>(widget).unwrap().view3d.borrow().as_ref().unwrap().brush.erosion.is_none() {
                break;
            }
            assert!(Instant::now() < until, "erosion job did not finish");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn finished_erosion_is_one_undo_step_on_base_and_on_edit_layer() {
        let (folder, mut ui, widget, base_path, lies) = setup_steep_terrain();
        let root = folder.path().to_owned();
        let peak_before = ui.get::<EngineWorkspaceView>(widget).unwrap().document.as_ref().unwrap()
            .lands.get(&base_path).unwrap().heights.at(IVec2::ZERO);
        assert!(peak_before > 10.0);

        // Run erosion on Base.
        {
            let view = ui.get_mut::<EngineWorkspaceView>(widget).unwrap();
            let document = view.document.as_mut().unwrap();
            let viewport = view.view3d.get_mut().as_mut().unwrap();
            let job = Erosion::start(document, &root, &viewport.scene.world, lies.clone(), Shape::Thermal { amount: 1.0, talus: 20.0 }).unwrap();
            viewport.brush.erosion = Some(job);
        }
        run_until_done(&mut ui, widget);
        let peak_after = ui.get::<EngineWorkspaceView>(widget).unwrap().document.as_ref().unwrap()
            .lands.get(&base_path).unwrap().heights.at(IVec2::ZERO);
        assert!(peak_after < peak_before, "base peak should erode: {peak_before} -> {peak_after}");

        // One undo restores base heights completely.
        ui.get_mut::<EngineWorkspaceView>(widget).unwrap().document.as_mut().unwrap().undo();
        let peak_undone = ui.get::<EngineWorkspaceView>(widget).unwrap().document.as_ref().unwrap()
            .lands.get(&base_path).unwrap().heights.at(IVec2::ZERO);
        assert!((peak_undone - peak_before).abs() < 1e-4, "undo restores base: {peak_undone} vs {peak_before}");

        // Add an edit layer and run erosion on that layer.
        let layer_path = {
            let view = ui.get_mut::<EngineWorkspaceView>(widget).unwrap();
            let document = view.document.as_mut().unwrap();
            let before = document.source.clone();
            let asset = layers::import(document, 0, &root, &layers::import_path(document, 0, &root).unwrap(), Heights::new(1.0), before).unwrap();
            let viewport = view.view3d.get_mut().as_mut().unwrap();
            viewport.read_now(document);
            document.lands.show(&mut viewport.scene.world);
            horizon::components3d::TerrainHeights3D::refresh(&mut viewport.scene.world);
            let id = viewport.scene.id_of(0).unwrap();
            let terrain = viewport.scene.world.get::<Terrain3D>(id).unwrap();
            let place = viewport.scene.world.world_matrix(id).unwrap();
            let layer_lies = Lies::of(&viewport.scene.world, id, terrain, place).unwrap().edit_layer(Some(asset.clone()));
            let job = Erosion::start(document, &root, &viewport.scene.world, layer_lies, Shape::Thermal { amount: 1.0, talus: 20.0 }).unwrap();
            viewport.brush.erosion = Some(job);
            asset
        };
        let layer_str = layer_path.as_str().to_owned();
        run_until_done(&mut ui, widget);
        let layer_delta = ui.get::<EngineWorkspaceView>(widget).unwrap().document.as_ref().unwrap()
            .lands.get(&layer_str).unwrap().heights.at(IVec2::ZERO);
        assert!(layer_delta < -0.01, "layer should record negative erosion delta at peak: {layer_delta}");
        // Base stays untouched when eroding on a layer.
        assert!((ui.get::<EngineWorkspaceView>(widget).unwrap().document.as_ref().unwrap()
            .lands.get(&base_path).unwrap().heights.at(IVec2::ZERO) - peak_before).abs() < 1e-4);

        // One undo reverts the layer erosion delta back to 0.
        ui.get_mut::<EngineWorkspaceView>(widget).unwrap().document.as_mut().unwrap().undo();
        let layer_undone = ui.get::<EngineWorkspaceView>(widget).unwrap().document.as_ref().unwrap()
            .lands.get(&layer_str).unwrap().heights.at(IVec2::ZERO);
        assert!(layer_undone.abs() < 1e-4, "undo restores layer delta: {layer_undone}");
    }

    #[test]
    fn cancelling_erosion_or_changing_the_scene_leaves_heights_unchanged() {
        let (folder, mut ui, widget, base_path, lies) = setup_steep_terrain();
        let root = folder.path().to_owned();
        let original_source = ui.get::<EngineWorkspaceView>(widget).unwrap().document.as_ref().unwrap().source.clone();
        let peak_before = ui.get::<EngineWorkspaceView>(widget).unwrap().document.as_ref().unwrap()
            .lands.get(&base_path).unwrap().heights.at(IVec2::ZERO);

        // Cancel leaves source and heights unchanged.
        {
            let view = ui.get_mut::<EngineWorkspaceView>(widget).unwrap();
            let document = view.document.as_mut().unwrap();
            let viewport = view.view3d.get_mut().as_mut().unwrap();
            let job = Erosion::start(document, &root, &viewport.scene.world, lies.clone(), Shape::Thermal { amount: 1.0, talus: 20.0 }).unwrap();
            viewport.brush.erosion = Some(job);
            view.cancel_erosion();
        }
        run_until_done(&mut ui, widget);
        let view = ui.get::<EngineWorkspaceView>(widget).unwrap();
        assert_eq!(view.document.as_ref().unwrap().source, original_source);
        assert_eq!(view.document.as_ref().unwrap().lands.get(&base_path).unwrap().heights.at(IVec2::ZERO), peak_before);

        // Scene changed while erosion ran discards result and keeps the scene's own heights.
        {
            let view = ui.get_mut::<EngineWorkspaceView>(widget).unwrap();
            let document = view.document.as_mut().unwrap();
            let viewport = view.view3d.get_mut().as_mut().unwrap();
            let job = Erosion::start(document, &root, &viewport.scene.world, lies, Shape::Thermal { amount: 1.0, talus: 20.0 }).unwrap();
            viewport.brush.erosion = Some(job);
            document.write_field(0, None, "position", "(2, 0, 0)".into()).unwrap();
        }
        let changed_source = ui.get::<EngineWorkspaceView>(widget).unwrap().document.as_ref().unwrap().source.clone();
        run_until_done(&mut ui, widget);
        let view = ui.get::<EngineWorkspaceView>(widget).unwrap();
        assert_eq!(view.document.as_ref().unwrap().source, changed_source);
        assert_eq!(view.document.as_ref().unwrap().lands.get(&base_path).unwrap().heights.at(IVec2::ZERO), peak_before);
    }

    #[test]
    fn tick_erosion_redraws_only_when_progress_changes() {
        let (_folder, mut ui, widget, base_path, _lies) = setup_steep_terrain();
        let bounds = Rect::new(0.0, 0.0, 1000.0, 600.0);
        let (_send, answer) = mpsc::channel();
        let status = Arc::new(Status::default());
        {
            let view = ui.get_mut::<EngineWorkspaceView>(widget).unwrap();
            let doc = view.document.as_ref().unwrap();
            view.view3d.get_mut().as_mut().unwrap().brush.erosion = Some(Erosion {
                status: status.clone(),
                shown: 0,
                answer,
                document: doc.path.clone(),
                state: doc.state(),
                path: base_path,
            });
        }
        // Let one-time scene startup (tree/dock placement and background cell planning) settle before checking rest.
        let deadline = Instant::now() + Duration::from_secs(20);
        let mut last_askers = Vec::new();
        let mut settled = false;
        while Instant::now() < deadline {
            ui.draw(&mut horizon_graphics::Canvas::new(), 1.0);
            let (_, askers) = horizon_ui::costs::askers_of(|| ui.update(&InputState::default(), bounds, 1.0 / 60.0));
            let planned = ui.get::<EngineWorkspaceView>(widget).unwrap().cells_planned();
            if planned && !ui.needs_redraw() {
                settled = true;
                break;
            }
            last_askers = askers;
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(settled, "erosion viewport never settled at steady 0%, redraw requested by {last_askers:?}");
        assert!(ui.redraw_after_seconds().is_some_and(|s| s <= 0.051));

        // Another steady tick at 0% must stay quiet and only keep the 50 ms poll timer.
        let (_, askers) = horizon_ui::costs::askers_of(|| ui.update(&InputState::default(), bounds, 1.0 / 60.0));
        assert!(!ui.needs_redraw(), "unchanged erosion progress must not request immediate redraw, asked by {askers:?}");
        assert!(ui.redraw_after_seconds().is_some_and(|s| s <= 0.051));

        // Progress advances to 35%: must request immediate redraw once, then stay quiet at 35%.
        status.progress.store(35, Ordering::Relaxed);
        ui.update(&InputState::default(), bounds, 1.0 / 60.0);
        assert!(ui.needs_redraw(), "changed erosion progress must request redraw");
        ui.draw(&mut horizon_graphics::Canvas::new(), 1.0);

        let (_, askers) = horizon_ui::costs::askers_of(|| ui.update(&InputState::default(), bounds, 1.0 / 60.0));
        assert!(!ui.needs_redraw(), "steady erosion progress at 35% must not request immediate redraw, asked by {askers:?}");
        assert!(ui.redraw_after_seconds().is_some_and(|s| s <= 0.051));
    }
}
