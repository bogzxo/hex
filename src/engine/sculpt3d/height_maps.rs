//! The terrain height-map picker, its preview, and the background import and export work.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, mpsc};

use glam::{Vec2, Vec3};
use horizon::components3d::{AssetPath, PreparedHeightLayer, Terrain3D, TerrainHeights3D};
use horizon::graphics::{Filter, Image};
use horizon::terrain::{Area, ElevationMap, HeightImport, Heights};
use horizon_ui::EventCtx;

use crate::engine::{Edit, EngineWorkspaceView};

use super::{Lies, layers, map_heights, write_map_grid};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::engine) enum Field {
    Low,
    High,
    Width,
    Depth,
    X,
    Z,
}

impl Field {
    pub fn label(self) -> &'static str {
        match self {
            Self::Low => "Lowest",
            Self::High => "Highest",
            Self::Width => "Width",
            Self::Depth => "Depth",
            Self::X => "Position X",
            Self::Z => "Position Z",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::engine) enum Press {
    Edit(Field),
    Add,
    Replace,
    Whole,
    Sized,
    Apply,
    Cancel,
}

struct Decoded {
    map: ElevationMap,
    thumbnail: Vec<u8>,
}

pub(in crate::engine) struct Preview {
    map: Arc<ElevationMap>,
    pub picture: Option<Image>,
    pub levels: [f32; 2],
    pub size: Vec2,
    pub middle: Vec2,
    pub whole: bool,
    pub blend: HeightImport,
}

impl Preview {
    pub fn pixels(&self) -> [usize; 2] {
        self.map.size
    }

    pub fn ratio_warning(&self) -> bool {
        let [wide, deep] = self.map.size;
        let scale = self.size.x / self.size.y * (deep - 1) as f32 / (wide - 1) as f32;
        (scale - 1.0).abs() > 0.01
    }

    pub fn value(&self, field: Field) -> f32 {
        match field {
            Field::Low => self.levels[0],
            Field::High => self.levels[1],
            Field::Width => self.size.x,
            Field::Depth => self.size.y,
            Field::X => self.middle.x,
            Field::Z => self.middle.y,
        }
    }

    fn set(&mut self, field: Field, value: f32) {
        *match field {
            Field::Low => &mut self.levels[0],
            Field::High => &mut self.levels[1],
            Field::Width => &mut self.size.x,
            Field::Depth => &mut self.size.y,
            Field::X => &mut self.middle.x,
            Field::Z => &mut self.middle.y,
        } = value;
    }
}

enum Step {
    Reading(mpsc::Receiver<Result<Decoded, String>>),
    Preview(Preview),
    Applying {
        path: AssetPath,
        answer: mpsc::Receiver<Option<(Heights, PreparedHeightLayer)>>,
    },
}

pub(in crate::engine) struct Import {
    pub name: String,
    doc: PathBuf,
    state: u64,
    entity: usize,
    lies: Lies,
    base: Heights,
    whole_size: Vec2,
    progress: Arc<AtomicU32>,
    shown: u32,
    cancel: Arc<AtomicBool>,
    pub(in crate::engine) scroll: f32,
    most_scroll: f32,
    panel: Option<horizon_core::Rect>,
    step: Step,
}

impl Drop for Import {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

impl Import {
    pub(in crate::engine) fn set_scroll_bounds(&mut self, panel: Option<horizon_core::Rect>, most_scroll: f32) {
        self.panel = panel;
        self.most_scroll = most_scroll.max(0.0);
        self.scroll = self.scroll.clamp(0.0, self.most_scroll);
    }

    pub(in crate::engine) fn scroll_at(&mut self, point: Vec2, amount: f32) -> bool {
        if self.most_scroll <= 0.0 || self.panel.is_none_or(|panel| !panel.contains(point)) {
            return false;
        }
        self.scroll = (self.scroll - amount).clamp(0.0, self.most_scroll);
        true
    }

    pub fn preview(&self) -> Option<&Preview> {
        match &self.step {
            Step::Preview(preview) => Some(preview),
            _ => None,
        }
    }

    pub fn status(&self) -> String {
        if matches!(&self.step, Step::Reading(_)) {
            "Reading height map…".to_owned()
        } else {
            format!(
                "Preparing layer · {}%",
                self.progress.load(Ordering::Relaxed)
            )
        }
    }

    fn target(&self, preview: &Preview) -> Area {
        if preview.whole {
            return self.lies.area;
        }
        self.lies.map_coverage(preview.size, preview.middle)
    }

    pub fn outline(&self) -> Option<[Vec3; 4]> {
        let preview = self.preview()?;
        let area = self.target(preview).overlap(&self.lies.area);
        if area.is_empty() {
            return None;
        }
        let low = area.min;
        let high = area.max - 1;
        let corners = [
            low,
            glam::IVec2::new(high.x, low.y),
            high,
            glam::IVec2::new(low.x, high.y),
        ];
        Some(corners.map(|corner| {
            let at = corner.as_vec2() * self.lies.cell;
            self.lies
                .place
                .transform_point3(Vec3::new(at.x, self.base.at(corner) + 0.05, at.y))
        }))
    }
}

impl Lies {
    fn metres_per_corner(&self) -> Vec2 {
        Vec2::new(
            self.place.matrix3.x_axis.length(),
            self.place.matrix3.z_axis.length(),
        ) * self.cell
    }

    pub(in crate::engine) fn map_coverage(&self, size: Vec2, middle: Vec2) -> Area {
        let cell = self.metres_per_corner().as_dvec2();
        let half = size.as_dvec2() * 0.5;
        let middle = middle.as_dvec2();
        let low = ((middle - half) / cell - 0.001).ceil();
        let high = ((middle + half) / cell + 0.001).floor() + 1.0;
        if !low.is_finite()
            || !high.is_finite()
            || (high - low).max_element() > i32::MAX as f64
            || low.min_element() < i32::MIN as f64
            || high.max_element() > i32::MAX as f64
            || high.cmple(low).any()
        {
            return Area::EMPTY;
        }
        Area::new(low.as_ivec2(), high.as_ivec2())
    }

    pub(in crate::engine) fn map_area(&self) -> Area {
        self.area
    }

    pub(in crate::engine) fn map_height_scale(&self) -> f32 {
        self.place.matrix3.y_axis.length().max(1e-6)
    }

    pub(in crate::engine) fn map_base(&self, world: &horizon::scene::World) -> Option<Heights> {
        Terrain3D::sculpted_of(world, self.id)
    }
}

pub(in crate::engine) struct Export {
    answer: mpsc::Receiver<Result<String, String>>,
}

fn image_of(map: &ElevationMap) -> Vec<u8> {
    (0..64)
        .flat_map(|z| {
            (0..128).flat_map(move |x| {
                let at = Vec2::new(x as f32 / 127.0, z as f32 / 63.0);
                let gray = (map.preview_at(at).clamp(0.0, 1.0) * 255.0).round() as u8;
                [gray, gray, gray, 255]
            })
        })
        .collect()
}

impl EngineWorkspaceView {
    pub(in crate::engine) fn prepare_height_map(&mut self, file: &Path) -> Result<(), String> {
        let entity = self.chosen_to_paint().ok_or("Select a terrain first.")?;
        let (Some(document), Some(view)) = (&self.document, self.view3d.get_mut()) else {
            return Err("No scene is open.".into());
        };
        let lies = view
            .brush
            .canvas
            .land
            .clone()
            .ok_or("Select a sculpted terrain first.")?;
        let base = Terrain3D::sculpted_of(&view.scene.world, lies.id)
            .ok_or("The terrain heights are still loading.")?;
        let name = file
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        if !ElevationMap::is_name(&name) {
            return Err("Choose a PNG, RAW, R16 or EXR height map.".into());
        }
        let whole_size = (lies.area.size() - 1).as_vec2() * lies.metres_per_corner();
        let (send, answer) = mpsc::channel();
        let (file, filename) = (file.to_owned(), name.clone());
        let cancel = Arc::new(AtomicBool::new(false));
        let cancelled = cancel.clone();
        std::thread::Builder::new()
            .name("read-height-map".into())
            .spawn(move || {
                let result = std::fs::read(&file)
                    .map_err(|why| why.to_string())
                    .and_then(|bytes| ElevationMap::read(&filename, &bytes));
                if !cancelled.load(Ordering::Relaxed) {
                    let result = result
                        .map(|map| Decoded {
                            thumbnail: image_of(&map),
                            map,
                        })
                        .map_err(|why| format!("Can't read {filename}: {why}"));
                    let _ = send.send(result);
                }
            })
            .map_err(|why| why.to_string())?;
        view.brush.height_import = Some(Import {
            name,
            doc: document.path.clone(),
            state: document.state(),
            entity,
            lies,
            base,
            whole_size,
            progress: Arc::new(AtomicU32::new(0)),
            shown: 0,
            cancel,
            scroll: 0.0,
            most_scroll: 0.0,
            panel: None,
            step: Step::Reading(answer),
        });
        Ok(())
    }

    pub(in crate::engine) fn edit_height_map(&mut self, press: Press) {
        if press == Press::Cancel {
            if let Some(view) = self.view3d.get_mut() {
                view.brush.height_import = None;
            }
            return;
        }
        if press == Press::Apply {
            let result = self.apply_height_map();
            self.result(result);
            return;
        }
        let Some(import) = self
            .view3d
            .get_mut()
            .as_mut()
            .and_then(|view| view.brush.height_import.as_mut())
        else {
            return;
        };
        let whole_size = import.whole_size;
        let Step::Preview(preview) = &mut import.step else {
            return;
        };
        match press {
            Press::Edit(field) => {
                let value = preview.value(field).to_string();
                self.begin_edit(Edit::TerrainMap(field), value);
            }
            Press::Add => preview.blend = HeightImport::Add,
            Press::Replace => preview.blend = HeightImport::Replace,
            Press::Whole => {
                (preview.whole, preview.size, preview.middle) = (true, whole_size, Vec2::ZERO)
            }
            Press::Sized => preview.whole = false,
            Press::Apply | Press::Cancel => {}
        }
    }

    pub(in crate::engine) fn write_height_map_field(
        &mut self,
        field: Field,
        value: &str,
    ) -> Result<(), String> {
        let value = value
            .trim()
            .parse::<f32>()
            .ok()
            .filter(|value| value.is_finite())
            .ok_or("Enter a number in meters.")?;
        if matches!(field, Field::Width | Field::Depth) && value <= 0.0 {
            return Err("Enter a size greater than zero.".into());
        }
        let Some(import) = self
            .view3d
            .get_mut()
            .as_mut()
            .and_then(|view| view.brush.height_import.as_mut())
        else {
            return Ok(());
        };
        if let Step::Preview(preview) = &mut import.step {
            preview.set(field, value);
        }
        Ok(())
    }

    fn apply_height_map(&mut self) -> Result<(), String> {
        let (Some(document), Some(view)) = (&self.document, self.view3d.get_mut()) else {
            return Ok(());
        };
        let Some(import) = &mut view.brush.height_import else {
            return Ok(());
        };
        if document.path != import.doc || document.state() != import.state {
            return Err(
                "The scene changed. Open the height map again to use the new terrain.".into(),
            );
        }
        let Some(preview) = import.preview() else {
            return Ok(());
        };
        let target = import.target(preview);
        let within = import.lies.area;
        if target.overlap(&within).is_empty() {
            return Err("Move the height map onto the terrain or choose Whole Terrain.".into());
        }
        if preview.levels[0] > preview.levels[1] {
            return Err("The lowest height must be at or below the highest height.".into());
        }
        let map = preview.map.clone();
        let blend = preview.blend;
        let world = &view.scene.world;
        let grid = Terrain3D::sculpted_of(world, import.lies.id)
            .ok_or("The terrain heights are still loading.")?;
        let inputs = Terrain3D::edit_layer_inputs(world, import.lies.id)
            .ok_or("The terrain edit layers are still loading.")?;
        let path = layers::import_path(document, import.entity, &view.library.root)?;
        let added = path.clone();
        let vertical = import.lies.place.matrix3.y_axis.length().max(1e-6);
        let levels = preview.levels.map(|metres| metres / vertical);
        let (progress, cancel) = (import.progress.clone(), import.cancel.clone());
        let (send, answer) = mpsc::channel();
        std::thread::Builder::new()
            .name("import-height-map".into())
            .spawn(move || {
                let delta = map.differences(&grid, target, within, levels, blend, &mut |at| {
                    progress.store((at * 80.0).round() as u32, Ordering::Relaxed);
                    !cancel.load(Ordering::Relaxed)
                });
                let result = delta
                    .filter(|_| !cancel.load(Ordering::Relaxed))
                    .and_then(|delta| {
                        let sum = inputs.prepare(added, &delta)?;
                        Some((delta, sum))
                    });
                progress.store(100, Ordering::Relaxed);
                let _ = send.send(result);
            })
            .map_err(|why| why.to_string())?;
        self.last_height_range = preview.levels;
        import.step = Step::Applying { path, answer };
        Ok(())
    }

    pub(in crate::engine) fn export_height_map(&mut self, file: &Path) -> Result<(), String> {
        let (Some(document), Some(view)) = (&self.document, self.view3d.get_mut()) else {
            return Err("No scene is open.".into());
        };
        if view.brush.height_export.is_some() {
            return Err("Another height map is being exported.".into());
        }
        let lies = view
            .brush
            .canvas
            .land
            .as_ref()
            .ok_or("Select a terrain first.")?;
        let grid = map_heights(document, &view.scene.world, lies)?;
        let (area, file, scale) = (lies.area, file.to_owned(), lies.map_height_scale());
        let (send, answer) = mpsc::channel();
        std::thread::Builder::new()
            .name("write-height-map".into())
            .spawn(move || {
                let result = write_map_grid(&grid, area, scale, &file).map(|[low, high]| {
                    if ElevationMap::is_exr(&file.to_string_lossy()) {
                        format!(
                            "Exported {} with heights from {low:.3} m to {high:.3} m.",
                            file.display()
                        )
                    } else {
                        format!(
                            "Exported {}. Black is {low:.2} m, white is {high:.2} m.",
                            file.display()
                        )
                    }
                });
                let _ = send.send(result);
            })
            .map_err(|why| why.to_string())?;
        view.brush.height_export = Some(Export { answer });
        Ok(())
    }

    pub(in crate::engine) fn tick_height_maps(&mut self, ctx: &mut EventCtx) {
        let Some(view) = self.view3d.get_mut() else {
            return;
        };
        let mut notice = None;
        if let Some(export) = &view.brush.height_export {
            match export.answer.try_recv() {
                Ok(result) => {
                    view.brush.height_export = None;
                    notice = Some(result);
                }
                Err(mpsc::TryRecvError::Empty) => ctx.redraw_after(0.05),
                Err(mpsc::TryRecvError::Disconnected) => {
                    view.brush.height_export = None;
                    notice = Some(Err("The height map export stopped.".into()));
                }
            }
        }
        if let Some(import) = &mut view.brush.height_import {
            match &import.step {
                Step::Reading(answer) => match answer.try_recv() {
                    Ok(Ok(decoded)) => {
                        import.step = Step::Preview(Preview {
                            picture: Image::from_rgba(128, 64, decoded.thumbnail, Filter::Linear)
                                .ok(),
                            levels: decoded.map.metres.unwrap_or(self.last_height_range),
                            map: Arc::new(decoded.map),
                            size: import.whole_size,
                            middle: Vec2::ZERO,
                            whole: true,
                            blend: HeightImport::Replace,
                        });
                        ctx.redraw();
                    }
                    Ok(Err(why)) => {
                        view.brush.height_import = None;
                        notice = Some(Err(why));
                    }
                    Err(mpsc::TryRecvError::Empty) => ctx.redraw_after(0.05),
                    Err(mpsc::TryRecvError::Disconnected) => {
                        view.brush.height_import = None;
                        notice = Some(Err("The height map reader stopped.".into()));
                    }
                },
                Step::Applying { path, answer } => match answer.try_recv() {
                    Ok(Some((delta, prepared))) => {
                        let (scene, state, entity, name, path) = (
                            import.doc.clone(), import.state, import.entity, import.name.clone(), path.clone(),
                        );
                        view.brush.height_import = None;
                        let result = self
                            .document
                            .as_mut()
                            .filter(|doc| doc.path == scene && doc.state() == state)
                            .ok_or("The scene changed while the height map was being prepared.")
                            .map_err(str::to_owned)
                            .and_then(|document| {
                                let before = document.source.clone();
                                let asset = layers::import(
                                    document,
                                    entity,
                                    &view.library.root,
                                    &path,
                                    delta,
                                    before,
                                )?;
                                view.read_now(document);
                                document.lands.show(&mut view.scene.world);
                                view.scene
                                    .world
                                    .resources
                                    .get_or_default::<TerrainHeights3D>()
                                    .offer_edit_layer(prepared);
                                Ok(asset)
                            });
                        notice = Some(result.map(|path| {
                            view.brush.edit_layer = Some(path);
                            format!("Added {name} as a height edit layer.")
                        }));
                    }
                    Ok(None) | Err(mpsc::TryRecvError::Disconnected) => {
                        view.brush.height_import = None;
                        notice = Some(Err("The height differences could not be prepared.".into()));
                    }
                    Err(mpsc::TryRecvError::Empty) => {
                        let percent = import.progress.load(Ordering::Relaxed);
                        if percent != import.shown {
                            import.shown = percent;
                            ctx.redraw();
                        }
                        ctx.redraw_after(0.05);
                    }
                },
                Step::Preview(_) => {}
            }
        }
        if let Some(result) = notice {
            match result {
                Ok(note) => self.push_console(note, false),
                Err(why) => self.push_console(why, true),
            }
            ctx.redraw();
        }
    }
}

#[cfg(test)]
pub(in crate::engine) fn test_preview_with_custom_coverage() -> Import {
    use glam::IVec2;

    let mut grid = Heights::new(1.0);
    grid.write(Area::new(IVec2::ZERO, IVec2::new(8, 4)), &[10.0; 32]);
    let (bytes, _) = grid.to_elevation_exr(Area::new(IVec2::ZERO, IVec2::new(8, 4))).unwrap();
    let map = ElevationMap::read("hills.exr", &bytes).unwrap();
    let lies = Lies {
        id: horizon::scene::World::new().spawn("Land"),
        path: AssetPath::new("terrain/Base"),
        edit_layer: None,
        cell: 1.0,
        area: Area::new(IVec2::splat(-8), IVec2::splat(9)),
        place: glam::Affine3::IDENTITY,
    };
    Import {
        name: "hills.exr".into(),
        doc: PathBuf::from("Yard.scene.hor"),
        state: 0,
        entity: 0,
        lies,
        base: Heights::new(1.0),
        whole_size: Vec2::new(16.0, 16.0),
        progress: Arc::new(AtomicU32::new(0)),
        shown: 0,
        cancel: Arc::new(AtomicBool::new(false)),
        scroll: 0.0,
        most_scroll: 0.0,
        panel: None,
        step: Step::Preview(Preview {
            picture: Image::from_rgba(128, 64, image_of(&map), Filter::Linear).ok(),
            levels: [0.0, 20.0],
            map: Arc::new(map),
            size: Vec2::new(10.0, 10.0),
            middle: Vec2::new(1.0, -1.0),
            whole: false,
            blend: HeightImport::Replace,
        }),
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use glam::{Affine3, IVec2, Quat};
    use horizon_core::Rect;
    use horizon_input::InputState;
    use horizon_ui::{Ui, WidgetId};

    use super::*;
    use crate::engine::document::{Document, next_revision};
    use crate::engine::viewport3d::Viewport3D;

    const SCENE: &str = "scene 3d\nentity Land {\n    Terrain3D ground { size: (16, 16), cell: 1, heights: \"terrain/Base\" },\n}\n";

    fn setup_non_flat_terrain() -> (tempfile::TempDir, Ui, WidgetId, PathBuf) {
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
                // Sloped non-flat ground: height = 10.0 + 0.5 * x.
                values.push(10.0 + 0.5 * x as f32);
            }
        }
        base.write(area, &values);
        document.lands.open("terrain/Base", root.join("terrain/Base"), base.clone(), Some(base), next_revision());

        // Write a 4x4 EXR file with constant 4.0 m elevation.
        let exr_path = root.join("plateau.exr");
        let map_grid = {
            let mut g = Heights::new(1.0);
            g.write(Area::new(IVec2::ZERO, IVec2::splat(4)), &[4.0; 16]);
            g
        };
        write_map_grid(&map_grid, Area::new(IVec2::ZERO, IVec2::splat(4)), 1.0, &exr_path).unwrap();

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
        viewport.brush.canvas.land = Lies::of(&viewport.scene.world, id, terrain, place);
        *view.view3d.get_mut() = Some(Box::new(viewport));
        view.select(Some(0));
        // A terrain is only painted with the tool for it.
        view.viewport.tool = crate::engine::gizmos::Tool::Rect;

        let mut ui = Ui::new();
        let widget = ui.add(view);
        ui.style_mut(widget).unwrap().size = Vec2::new(1000.0, 600.0);
        (folder, ui, widget, exr_path)
    }

    fn wait_preview(ui: &mut Ui, widget: WidgetId) {
        let bounds = Rect::new(0.0, 0.0, 1000.0, 600.0);
        let until = Instant::now() + Duration::from_secs(20);
        loop {
            ui.update(&InputState::default(), bounds, 1.0 / 60.0);
            if ui.get::<EngineWorkspaceView>(widget).unwrap().view3d.borrow().as_ref().unwrap()
                .brush.height_import.as_ref().is_some_and(|job| job.preview().is_some())
            {
                break;
            }
            assert!(Instant::now() < until, "height map preview never became ready");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn wait_import_finished(ui: &mut Ui, widget: WidgetId) {
        let bounds = Rect::new(0.0, 0.0, 1000.0, 600.0);
        let until = Instant::now() + Duration::from_secs(20);
        loop {
            ui.update(&InputState::default(), bounds, 1.0 / 60.0);
            if ui.get::<EngineWorkspaceView>(widget).unwrap().view3d.borrow().as_ref().unwrap().brush.height_import.is_none() {
                break;
            }
            assert!(Instant::now() < until, "height map import never finished");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn cancel_in_reading_preview_and_applying_leaves_nothing_behind() {
        let (_folder, mut ui, widget, exr_path) = setup_non_flat_terrain();
        let original = ui.get::<EngineWorkspaceView>(widget).unwrap().document.as_ref().unwrap().source.clone();

        // 1. Cancel while reading.
        {
            let view = ui.get_mut::<EngineWorkspaceView>(widget).unwrap();
            view.prepare_height_map(&exr_path).unwrap();
            view.edit_height_map(Press::Cancel);
            assert!(view.view3d.borrow().as_ref().unwrap().brush.height_import.is_none());
        }
        assert_eq!(ui.get::<EngineWorkspaceView>(widget).unwrap().document.as_ref().unwrap().source, original);
        assert_eq!(ui.get::<EngineWorkspaceView>(widget).unwrap().document.as_ref().unwrap().unsaved_lands().count(), 1);

        // 2. Cancel in preview.
        ui.get_mut::<EngineWorkspaceView>(widget).unwrap().prepare_height_map(&exr_path).unwrap();
        wait_preview(&mut ui, widget);
        ui.get_mut::<EngineWorkspaceView>(widget).unwrap().edit_height_map(Press::Cancel);
        assert!(ui.get::<EngineWorkspaceView>(widget).unwrap().view3d.borrow().as_ref().unwrap().brush.height_import.is_none());
        assert_eq!(ui.get::<EngineWorkspaceView>(widget).unwrap().document.as_ref().unwrap().source, original);
        assert_eq!(ui.get::<EngineWorkspaceView>(widget).unwrap().document.as_ref().unwrap().unsaved_lands().count(), 1);

        // 3. Cancel while preparing/applying.
        ui.get_mut::<EngineWorkspaceView>(widget).unwrap().prepare_height_map(&exr_path).unwrap();
        wait_preview(&mut ui, widget);
        {
            let view = ui.get_mut::<EngineWorkspaceView>(widget).unwrap();
            view.edit_height_map(Press::Apply);
            view.edit_height_map(Press::Cancel);
        }
        wait_import_finished(&mut ui, widget);
        assert_eq!(ui.get::<EngineWorkspaceView>(widget).unwrap().document.as_ref().unwrap().source, original);
        assert_eq!(ui.get::<EngineWorkspaceView>(widget).unwrap().document.as_ref().unwrap().unsaved_lands().count(), 1);
    }

    #[test]
    fn import_replace_and_add_give_expected_heights_and_undo_in_one_step() {
        let (_folder, mut ui, widget, exr_path) = setup_non_flat_terrain();
        let original = ui.get::<EngineWorkspaceView>(widget).unwrap().document.as_ref().unwrap().source.clone();

        // Replace mode on sloped base (10.0 + 0.5*x) with constant 4.0 m EXR -> delta = 4.0 - base.
        ui.get_mut::<EngineWorkspaceView>(widget).unwrap().prepare_height_map(&exr_path).unwrap();
        wait_preview(&mut ui, widget);
        {
            let view = ui.get_mut::<EngineWorkspaceView>(widget).unwrap();
            view.edit_height_map(Press::Replace);
            view.edit_height_map(Press::Apply);
        }
        wait_import_finished(&mut ui, widget);
        let replace_asset = ui.get::<EngineWorkspaceView>(widget).unwrap().view3d.borrow().as_ref().unwrap()
            .brush.edit_layer.clone().expect("layer selected");
        {
            let view = ui.get::<EngineWorkspaceView>(widget).unwrap();
            let doc = view.document.as_ref().unwrap();
            assert!(doc.source.contains("TerrainEditLayer3D"));
            let delta = &doc.lands.get(replace_asset.as_str()).unwrap().heights;
            // At x=0 base=10 -> delta=-6 -> sum=4; at x=4 base=12 -> delta=-8 -> sum=4.
            assert!((delta.at(IVec2::ZERO) - (-6.0)).abs() < 0.05, "replace delta at 0: {}", delta.at(IVec2::ZERO));
            assert!((delta.at(IVec2::new(4, 0)) - (-8.0)).abs() < 0.05, "replace delta at 4: {}", delta.at(IVec2::new(4, 0)));
        }

        // Undo removes the imported layer in one step.
        {
            let view = ui.get_mut::<EngineWorkspaceView>(widget).unwrap();
            view.document.as_mut().unwrap().undo();
            assert_eq!(view.document.as_ref().unwrap().source, original);
            // Its heights stay for Redo, but a save no longer writes them.
            assert!(view.document.as_ref().unwrap().unsaved_lands().all(|(path, _)| path != replace_asset.as_str()));
            let doc = view.document.as_ref().unwrap();
            let viewport = view.view3d.get_mut().as_mut().unwrap();
            viewport.read_now(doc);
            doc.lands.show(&mut viewport.scene.world);
        }

        // Add mode on sloped base with constant 4.0 m EXR -> delta = +4.0 everywhere -> sum = base + 4.0.
        ui.get_mut::<EngineWorkspaceView>(widget).unwrap().prepare_height_map(&exr_path).unwrap();
        wait_preview(&mut ui, widget);
        {
            let view = ui.get_mut::<EngineWorkspaceView>(widget).unwrap();
            view.edit_height_map(Press::Add);
            view.edit_height_map(Press::Apply);
        }
        wait_import_finished(&mut ui, widget);
        let add_asset = ui.get::<EngineWorkspaceView>(widget).unwrap().view3d.borrow().as_ref().unwrap()
            .brush.edit_layer.clone().expect("add layer selected");
        {
            let view = ui.get::<EngineWorkspaceView>(widget).unwrap();
            let doc = view.document.as_ref().unwrap();
            let delta = &doc.lands.get(add_asset.as_str()).unwrap().heights;
            assert!((delta.at(IVec2::ZERO) - 4.0).abs() < 0.05, "add delta at 0: {}", delta.at(IVec2::ZERO));
            assert!((delta.at(IVec2::new(4, 0)) - 4.0).abs() < 0.05, "add delta at 4: {}", delta.at(IVec2::new(4, 0)));
        }
    }

    #[test]
    fn import_refuses_invalid_inputs_outside_coverage_and_changed_scene() {
        let (_folder, mut ui, widget, exr_path) = setup_non_flat_terrain();
        ui.get_mut::<EngineWorkspaceView>(widget).unwrap().prepare_height_map(&exr_path).unwrap();
        wait_preview(&mut ui, widget);

        let view = ui.get_mut::<EngineWorkspaceView>(widget).unwrap();
        // Text input refused.
        assert_eq!(view.write_height_map_field(Field::Low, "abc"), Err("Enter a number in meters.".into()));
        // Size of 0 and negative size refused.
        assert!(view.write_height_map_field(Field::Width, "0").is_err());
        assert!(view.write_height_map_field(Field::Depth, "-4").is_err());
        // Lowest above highest refused on apply.
        view.write_height_map_field(Field::Low, "20").unwrap();
        view.write_height_map_field(Field::High, "5").unwrap();
        assert!(view.apply_height_map().is_err());

        // Map entirely outside terrain refused.
        view.write_height_map_field(Field::Low, "0").unwrap();
        view.write_height_map_field(Field::High, "10").unwrap();
        view.edit_height_map(Press::Sized);
        view.write_height_map_field(Field::Width, "4").unwrap();
        view.write_height_map_field(Field::Depth, "4").unwrap();
        view.write_height_map_field(Field::X, "500").unwrap();
        view.write_height_map_field(Field::Z, "500").unwrap();
        let why = view.apply_height_map().unwrap_err();
        assert!(why.contains("Move the height map onto the terrain"), "{why}");

        // Changed scene refused.
        view.edit_height_map(Press::Whole);
        view.document.as_mut().unwrap().write_field(0, None, "position", "(3, 0, 0)".into()).unwrap();
        let why = view.apply_height_map().unwrap_err();
        assert!(why.contains("The scene changed"), "{why}");
    }

    #[test]
    fn map_coverage_handles_scaled_and_rotated_terrain_and_outside_maps() {
        // Terrain scaled (2, 1, 3), cell = 1 m -> corners are 2 m apart on X, 3 m apart on Z.
        // Width 8 m (half 4 m) around x=2 m -> [-2, 6] m / 2 m/corner -> [-1, 3] inclusive -> Area(-1..4).
        // Depth 12 m (half 6 m) around z=3 m -> [-3, 9] m / 3 m/corner -> [-1, 3] inclusive -> Area(-1..4).
        let id = horizon::scene::World::new().spawn("Land");
        for degrees in 0..360 {
            let place = Affine3::from_scale_rotation_translation(
                Vec3::new(2.0, 1.0, 3.0),
                Quat::from_rotation_y((degrees as f32).to_radians()),
                Vec3::new(10.0, 0.0, -5.0),
            );
            let lies = Lies {
                id,
                path: AssetPath::new("terrain/Base"),
                edit_layer: None,
                cell: 1.0,
                area: Area::new(IVec2::splat(-10), IVec2::splat(11)),
                place,
            };
            let covered = lies.map_coverage(Vec2::new(8.0, 12.0), Vec2::new(2.0, 3.0));
            assert_eq!(covered, Area::new(IVec2::new(-1, -1), IVec2::new(4, 4)), "at {degrees} deg");
            assert!(!covered.overlap(&lies.area).is_empty());
            if degrees == 35 {
                let outside = lies.map_coverage(Vec2::new(4.0, 4.0), Vec2::new(200.0, 200.0));
                assert!(outside.overlap(&lies.area).is_empty());
            }
        }
    }

    #[test]
    fn tick_height_maps_redraws_only_when_applying_progress_changes() {
        let (_folder, mut ui, widget, _exr_path) = setup_non_flat_terrain();
        let bounds = Rect::new(0.0, 0.0, 1000.0, 600.0);
        let (_send, answer) = mpsc::channel();
        let progress = Arc::new(AtomicU32::new(0));
        {
            let view = ui.get_mut::<EngineWorkspaceView>(widget).unwrap();
            let doc = view.document.as_ref().unwrap();
            let lies = view.view3d.borrow().as_ref().unwrap().brush.canvas.land.clone().unwrap();
            view.view3d.get_mut().as_mut().unwrap().brush.height_import = Some(Import {
                name: "plateau.exr".into(),
                doc: doc.path.clone(),
                state: doc.state(),
                entity: 0,
                lies,
                base: Heights::new(1.0),
                whole_size: Vec2::new(16.0, 16.0),
                progress: progress.clone(),
                shown: 0,
                cancel: Arc::new(AtomicBool::new(false)),
                scroll: 0.0,
                most_scroll: 0.0,
                panel: None,
                step: Step::Applying { path: AssetPath::new("terrain/Layer1"), answer },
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
        assert!(settled, "import viewport never settled at steady 0%, redraw requested by {last_askers:?}");
        assert!(ui.redraw_after_seconds().is_some_and(|s| s <= 0.051));

        let (_, askers) = horizon_ui::costs::askers_of(|| ui.update(&InputState::default(), bounds, 1.0 / 60.0));
        assert!(!ui.needs_redraw(), "unchanged import progress must not request immediate redraw, asked by {askers:?}");
        assert!(ui.redraw_after_seconds().is_some_and(|s| s <= 0.051));

        progress.store(50, Ordering::Relaxed);
        ui.update(&InputState::default(), bounds, 1.0 / 60.0);
        assert!(ui.needs_redraw(), "changed import progress must request redraw");
        ui.draw(&mut horizon_graphics::Canvas::new(), 1.0);

        let (_, askers) = horizon_ui::costs::askers_of(|| ui.update(&InputState::default(), bounds, 1.0 / 60.0));
        assert!(!ui.needs_redraw(), "steady import progress at 50% must not request immediate redraw, asked by {askers:?}");
        assert!(ui.redraw_after_seconds().is_some_and(|s| s <= 0.051));
    }
}
