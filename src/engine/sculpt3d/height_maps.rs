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
    cancel: Arc<AtomicBool>,
    step: Step,
}

impl Drop for Import {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

impl Import {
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
        let low = ((middle - half) / cell).ceil();
        let high = ((middle + half) / cell).floor() + 1.0;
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
            cancel,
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
            .ok_or("Enter a finite distance in metres.")?;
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
                        ctx.redraw();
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
