//! The viewport brush for model growth. It picks the original triangles and paints along their surface in model space.

use std::path::{Path, PathBuf};
use std::sync::{Arc, PoisonError};

use glam::{Affine3A, Vec2, Vec3};
use horizon::assets3d::CookState;
use horizon::components3d::{AssetPath, Growth3D, GrowthFile3D, GrowthStatus, Growths3D, Mesh3D, MeshShapes3D, painted_parts};
use horizon::physics3d::{MeshRay, Physics3D, ShapeKey};
use horizon::scene::{ComponentId, EntityId, World};
use horizon::surface::{Brush, Mode, Paint, Patch};
use horizon_core::Rect;
use horizon_input::Key;
use horizon_ui::Theme;
use horizon_ui::overlay::{Form, Shape};

use super::super::document::{self, Document, FileChange, Stroke as Step, next_revision};
use super::super::file_editor::{ProjectSave, project_file, remove_project_file, save_project_file};
use super::super::ground3d::{Kept, free_path};
use super::super::growth_paint::{self, GrownStroke, GrowthPaints, disk_stamp, painted_name};
use super::super::library3d::Library3D;
use super::super::listing::Stamp;
use super::super::scene_change::{SceneChange, SceneFiles};
use super::super::EngineWorkspaceView;
use super::tool_panel::{Line, Part, Tracks, grown, share_of};
use super::{LOADING, SceneTool, Viewport3D, wake};

const KIND: u8 = 100;
const COAT: u8 = 101;
const MODE: u8 = 102;
const SIZE: u8 = 103;
const STRENGTH: u8 = 104;
const AMOUNT: u8 = 105;
const HEIGHT: u8 = 106;
const JOINTS: u8 = 107;
const TOP: u8 = 108;
const DAMP: u8 = 109;
const SEED: u8 = 110;
pub(super) const CLEAR: u8 = 111;
const GROW: u8 = 112;
const RESEED: u8 = 113;
const RADIUS: (f32, f32) = (0.05, 4.0);
const HIGHEST: f32 = 20.0;
const NAMES: &[&str] = &["Moss", "Ivy", "Lichen", "Grass"];
const KINDS: [&str; 4] = ["moss", "ivy", "lichen", "grass"];
const COLORS: [u32; 4] = [0x607049, 0x4c6135, 0xa6a072, 0x77884c];
const MODES: [Mode; 3] = [Mode::Add, Mode::Remove, Mode::Smooth];

#[derive(Clone, Copy, PartialEq)]
struct Recipe {
    amount: f32,
    height: f32,
    joints: f32,
    top: f32,
    damp: f32,
    seed: u32,
}

impl Recipe {
    fn of(look: &Growth3D) -> Self {
        Self { amount: look.amount, height: look.max_height, joints: look.joints, top: look.top_faces, damp: look.damp_side, seed: look.seed }
    }

    fn preset(kind: usize) -> Self {
        let mut recipe = Self::of(&Growth3D::default());
        (recipe.amount, recipe.height, recipe.joints, recipe.top, recipe.damp) = match kind {
            1 => (0.65, 5.0, 0.45, 0.2, 0.2),
            2 => (0.38, 0.0, 0.32, 0.45, 0.2),
            3 => (0.62, 1.2, 0.15, 0.96, 0.1),
            _ => (0.56, 1.5, 0.82, 0.48, 0.62),
        };
        recipe
    }

    fn fields(self) -> [(&'static str, String); 6] {
        [
            ("amount", format!("{:.4}", self.amount)),
            ("max_height", format!("{:.4}", self.height)),
            ("joints", format!("{:.4}", self.joints)),
            ("top_faces", format!("{:.4}", self.top)),
            ("damp_side", format!("{:.4}", self.damp)),
            ("seed", self.seed.to_string()),
        ]
    }
}

struct Coat {
    name: String,
    index: usize,
    id: ComponentId,
    look: Growth3D,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum SurfaceState {
    NeedsCoat,
    LoadingModel,
    PreparingCollision,
    PreparingCover,
    PreparingBoth,
    Ready,
    Error(String),
}

pub(super) struct Growing {
    of: Vec<String>,
    selected: String,
    coats: Vec<Coat>,
    known: Option<(u64, EntityId)>,
    recipe: Recipe,
    saved_recipe: Option<Recipe>,
    brush: Brush,
    mesh: Option<(ShapeKey, MeshRay)>,
    place: Affine3A,
    stroke: Option<Stroke>,
    pub(super) tracks: Tracks,
    state: SurfaceState,
}

impl Growing {
    fn new(of: Vec<String>) -> Self {
        Self {
            of, selected: KINDS[0].into(), coats: vec![], known: None, recipe: Recipe::preset(0), saved_recipe: None,
            brush: Brush::default(), mesh: None, place: Affine3A::IDENTITY, stroke: None, tracks: vec![], state: SurfaceState::NeedsCoat,
        }
    }

    fn is_ready(&self) -> bool {
        matches!(self.state, SurfaceState::Ready)
    }

    pub(super) fn awaits_model(&self) -> bool {
        matches!(self.state, SurfaceState::LoadingModel)
    }

    fn coat(&self) -> Option<&Coat> {
        self.coats.iter().find(|coat| coat.name == self.selected)
    }

    fn preset(&self) -> Option<usize> {
        KINDS.iter().position(|kind| *kind == self.selected)
    }

    fn select(&mut self, name: String) {
        self.selected = name;
        self.saved_recipe = self.coat().map(|coat| Recipe::of(&coat.look));
        self.recipe = self.saved_recipe.unwrap_or_else(|| Recipe::preset(self.preset().unwrap_or(0)));
    }

    fn follow(&mut self, scene: &super::DocumentWorld3D, library: &Library3D, document: &Document, index: usize) {
        let Some(id) = scene.id_of(index) else { return };
        let world = &scene.world;
        self.place = world.world_matrix(id).map_or(Affine3A::IDENTITY, Into::into);
        let active_mesh = world.entity(id).and_then(|entity| entity.enabled_components::<Mesh3D>().next());
        let key = active_mesh.and_then(|mesh| world.resources.get::<MeshShapes3D>()?.get(&mesh.asset));
        if self.mesh.as_ref().map(|(known, _)| *known) != key {
            self.mesh = key.and_then(|key| world.resources.get::<Physics3D>()?.shapes().mesh_ray(key).map(|mesh| (key, mesh)));
            if let Some((_, mesh)) = &self.mesh
                && !mesh.ready()
            {
                let mesh = mesh.clone();
                std::thread::spawn(move || mesh.prepare());
            }
        }

        let seen = (document.revision(), id);
        if self.known != Some(seen) && scene.is_up_to_date(document) {
            let ids = scene.components_of(document, index);
            self.coats = document.entities[index].components.iter().zip(ids).enumerate().filter_map(|(index, (source, id))| {
                let id = id?;
                let look = world.component::<Growth3D>(id)?.clone();
                Some(Coat { name: source.name.clone(), index, id, look })
            }).collect();
            if self.known.is_none() && self.coat().is_none() && let Some(coat) = self.coats.first() {
                self.select(coat.name.clone());
            }
            let recipe = self.coat().map(|coat| Recipe::of(&coat.look));
            if let Some(recipe) = recipe.filter(|recipe| Some(*recipe) != self.saved_recipe) {
                self.recipe = recipe;
            }
            self.saved_recipe = recipe;
            self.known = Some(seen);
        }

        let Some(coat) = self.coat() else {
            self.state = SurfaceState::NeedsCoat;
            return;
        };
        let Some(mesh) = active_mesh else {
            let reason = if world.get::<Mesh3D>(id).is_some() {
                "Can't paint: Mesh3D is disabled."
            } else {
                "Can't paint: entity has no Mesh3D."
            };
            self.state = SurfaceState::Error(reason.into());
            return;
        };
        if mesh.asset.is_empty() {
            self.state = SurfaceState::Error("Can't paint: Mesh3D has no asset.".into());
            return;
        }
        let coat_enabled = world.entity(id).is_some_and(|entity| {
            entity.component_infos().any(|info| info.id == coat.id && info.enabled)
        });
        if !coat_enabled {
            self.state = SurfaceState::Error(format!("Can't paint: Growth3D '{}' is disabled.", coat.name));
            return;
        }
        if let Some(why) = library.models.borrow().fault(mesh.asset.as_str()) {
            let reason = if why.ends_with('.') { why } else { format!("{why}.") };
            self.state = SurfaceState::Error(reason);
            return;
        }
        let Some(growths) = world.resources.get::<Growths3D>() else {
            self.state = SurfaceState::Error("Can't paint: growth system is not active for this scene.".into());
            return;
        };
        let cover_ready = match growths.status(coat.id) {
            GrowthStatus::Ready => growths.cells(coat.id).is_some(),
            GrowthStatus::PreparingCover => false,
            GrowthStatus::WaitingForModel => {
                self.state = SurfaceState::LoadingModel;
                return;
            }
            GrowthStatus::Disabled => {
                self.state = SurfaceState::Error(format!("Can't paint: Growth3D '{}' is disabled.", coat.name));
                return;
            }
            GrowthStatus::NoMesh => {
                self.state = SurfaceState::Error("Can't paint: Mesh3D is disabled or has no asset.".into());
                return;
            }
            GrowthStatus::ModelFailed(why) => {
                let reason = why.trim_end_matches('.');
                self.state = SurfaceState::Error(format!("Can't paint: model failed to load ({reason})."));
                return;
            }
            GrowthStatus::InvalidScale => {
                self.state = SurfaceState::Error("Can't paint: model scale is zero or invalid.".into());
                return;
            }
            GrowthStatus::EmptyMesh => {
                self.state = SurfaceState::Error("Can't paint: model has no triangles.".into());
                return;
            }
            GrowthStatus::NoGrowableSurfaces => {
                self.state = SurfaceState::Error("Can't paint: all material slots exclude growth.".into());
                return;
            }
        };
        if key.is_none() {
            self.state = SurfaceState::LoadingModel;
            return;
        }
        let Some((_, ray)) = &self.mesh else {
            self.state = SurfaceState::Error("Can't paint: model has no collision mesh.".into());
            return;
        };
        if !ray.ready() {
            self.state = if cover_ready { SurfaceState::PreparingCollision } else { SurfaceState::PreparingBoth };
            return;
        }
        if !ray.has_triangles() {
            self.state = SurfaceState::Error("Can't paint: model has no usable triangles.".into());
            return;
        }
        self.state = if cover_ready { SurfaceState::Ready } else { SurfaceState::PreparingCover };
    }

    pub(super) fn lines(&self) -> Vec<Line> {
        let cards = Line::Swatches(KIND, NAMES, &COLORS, self.preset().unwrap_or(NAMES.len()), "Choose the kind of growth");
        let mut lines = vec![Line::Title("Growth"), cards];
        let own = self.coats.iter().enumerate().filter(|(_, coat)| !KINDS.contains(&coat.name.as_str())).map(|(index, coat)| {
            Line::Choice(COAT, index, coat.name.clone(), coat.name == self.selected, "Paint this existing Growth3D")
        });
        lines.extend(own);
        lines.extend([
            Line::Pick(MODE, &["Paint", "Erase", "Smooth"], MODES.iter().position(|mode| *mode == self.brush.mode).unwrap_or(0), "Choose what the brush does"),
            Line::Number(SIZE, "Size", format!("{:.2} m", self.brush.radius * 2.0), share_of(RADIUS, self.brush.radius), "Change the brush size"),
            ratio(STRENGTH, "Strength", self.brush.strength, "Change the strength of a stroke"),
            Line::Section("Grow on Whole Model"),
            ratio(AMOUNT, "Amount", self.recipe.amount, "How much grows by itself"),
            Line::Number(HEIGHT, "Up To", if self.recipe.height == 0.0 { "No limit".into() } else { format!("{:.1} m", self.recipe.height) },
                (self.recipe.height / HIGHEST).clamp(0.0, 1.0), "How high it grows above the foot of the model"),
            ratio(JOINTS, "In Joints", self.recipe.joints, "How much growth fills joints first"),
            ratio(TOP, "Top Faces", self.recipe.top, "How much more grows on surfaces that face up"),
            ratio(DAMP, "Damp Side", self.recipe.damp, "How much less grows on the sunny side"),
            Line::NumberAction { which: SEED, name: "Seed", value: self.recipe.seed.to_string(), action: RESEED, label: "Reseed" },
            Line::Footer(vec![(CLEAR, "Clear Paint".into(), "Take away the strokes of this kind"), (GROW, "Grow".into(), "Apply the recipe to the whole surface")], Some(GROW)),
        ]);
        lines
    }

    pub(super) fn ring(&self, ray: (Vec3, Vec3), theme: &Theme) -> Option<Shape> {
        if !self.is_ready() {
            return None;
        }
        let (point, facing) = self.touch(ray)?;
        let at = self.place.transform_point3(point);
        let facing = Vec3::from(self.place.matrix3.inverse().transpose() * glam::Vec3A::from(facing)).normalize_or(Vec3::Y);
        let (u, v) = facing.any_orthonormal_pair();
        let places = (0..32).map(|i| {
            let (sin, cos) = (i as f32 * std::f32::consts::TAU / 32.0).sin_cos();
            at + (u * sin + v * cos) * self.brush.radius + facing * 0.002
        }).collect();
        Some(Shape::new(Form::Line { places, is_closed: true }).lined(1.5, theme.accent))
    }

    pub(super) fn hint(&self) -> &str {
        match &self.state {
            SurfaceState::Ready => "Drag to paint. Ctrl erases, Shift smooths. [ and ] change the size.",
            SurfaceState::NeedsCoat => "Choose a kind and press Grow to prepare it for painting.",
            SurfaceState::LoadingModel => "Preparing model mesh...",
            SurfaceState::PreparingCollision => "Preparing collision mesh...",
            SurfaceState::PreparingCover => "Preparing growth cover grid...",
            SurfaceState::PreparingBoth => "Preparing collision mesh and growth cover grid...",
            SurfaceState::Error(reason) => reason,
        }
    }

    fn touch(&self, (from, along): (Vec3, Vec3)) -> Option<(Vec3, Vec3)> {
        let back = self.place.inverse();
        let ray = (back.transform_point3(from), back.transform_vector3(along.try_normalize()?));
        (ray.0.is_finite() && ray.1.is_finite()).then_some(())?;
        self.mesh.as_ref()?.1.cast(ray.0, ray.1, 2000.0)
    }

    pub(super) fn held(&self) -> Option<&str> {
        self.stroke.as_ref().map(|stroke| stroke.name.as_str())
    }
}

fn ratio(id: u8, name: &'static str, share: f32, tip: &'static str) -> Line {
    Line::Number(id, name, format!("{:.0}%", share * 100.0), share, tip)
}

struct Stroke {
    index: usize,
    component: usize,
    id: ComponentId,
    revision: u64,
    original: String,
    name: String,
    file: PathBuf,
    from: Option<Stamp>,
    base: Arc<GrowthFile3D>,
    paint: Arc<Paint>,
    patch: Patch,
    brush: Brush,
    last: Vec2,
}

/// A newly written preset stays only if the scene accepts the associated edit.
struct NewMaterial {
    root: PathBuf,
    relative: String,
    text: String,
    keep: bool,
}

impl Drop for NewMaterial {
    fn drop(&mut self) {
        if !self.keep {
            _ = remove_project_file(&self.root, Path::new(&self.relative), |disk| disk == Some(self.text.as_bytes()));
        }
    }
}

fn source_paint(
    library: &Library3D, document: &Document, saves: &mut super::super::saves::Saves, name: &str, size: f32,
) -> Result<Option<(PathBuf, Arc<GrowthFile3D>, Option<Stamp>)>, String> {
    let file = growth_paint::paint_file(&library.root, name)?;
    let from = disk_stamp(&file);
    if saves.ask_growth_stroke(document, name, from) {
        return Ok(None);
    }
    if let Some(paint) = document.growth.edit_base(name, from)? {
        return Ok(Some((file, paint.clone(), from)));
    }
    let path = AssetPath::new(name);
    let mut cooks = library.cooks().lock().unwrap_or_else(PoisonError::into_inner);
    let paint = match cooks.growth_update(&path) {
        Some(CookState::Ready(paint)) if from.is_some() && cooks.growth_stamp(&path) == from => paint,
        Some(CookState::Ready(_)) if from.is_some() => {
            cooks.changed(&path);
            return Err(format!("Wait for Hex to read the changed file {name}."));
        }
        Some(CookState::Waiting | CookState::Cooking { .. }) => return Err(format!("Wait for Hex to read {name}.")),
        Some(CookState::Failed(error)) if from.is_some() => return Err(format!("Can't read {name}: {error}.")),
        _ if from.is_none() => growth_paint::empty(size),
        _ => return Err(format!("Wait for Hex to read {name}.")),
    };
    Ok(Some((file, paint, from)))
}

impl Viewport3D {
    pub(super) fn prune_growth(&mut self, document: &Document, chosen: &[usize]) {
        let Some(open) = &self.growing else { return };
        let keep = document.at_path(&open.of).is_some_and(|index| chosen == [index])
            && open.stroke.as_ref().is_none_or(|stroke| stroke.revision == document.revision());
        if !keep {
            self.discard_growth();
        }
    }

    pub(super) fn update_growth(&mut self, document: &Document, chosen: &[usize], frame: &mut horizon::Frame) {
        self.prune_growth(document, chosen);
        let Some(open) = &mut self.growing else { return };
        let Some(index) = document.at_path(&open.of).filter(|index| chosen == [*index]) else { return };
        let before = open.state.clone();
        open.follow(&self.scene, &self.library, document, index);
        if open.state != before {
            wake(frame, 0.0);
        }
        if matches!(open.state, SurfaceState::PreparingCollision | SurfaceState::PreparingBoth) {
            wake(frame, LOADING);
        }
    }

    pub(super) fn discard_growth(&mut self) {
        if let Some(open) = self.growing.take() && let Some(stroke) = open.stroke {
            stroke.release(&mut self.scene.world);
        }
    }
}

impl Stroke {
    fn release(&self, world: &mut World) {
        GrowthPaints::release(world, &self.name);
        if let Some(growth) = world.component_mut::<Growth3D>(self.id).filter(|growth| growth.painted == self.name) {
            growth.painted.clone_from(&self.original);
        }
    }
}

impl EngineWorkspaceView {
    pub(in crate::engine) fn can_grow(&self) -> bool {
        if self.running || self.chosen().len() != 1 {
            return false;
        }
        self.document.as_ref().zip(self.selected()).is_some_and(|(document, index)| {
            let node = &document.entities[index];
            node.component("Mesh3D").is_some() && !node.locked(&document.source)
        })
    }

    pub(super) fn open_growth(&mut self) {
        if !self.can_grow() || self.cut_saving() {
            return;
        }
        let Some(view) = self.view3d.get_mut() else { return };
        if view.growing.is_some() {
            view.discard_growth();
            return;
        }
        let Some((document, index)) = self.document.as_ref().zip(self.selected) else { return };
        view.keep_scene_tool(SceneTool::Growth);
        view.growing = Some(Growing::new(super::super::pipeline::path(document, index)));
        view.ruler.active = false;
        view.navigation.tests_path = false;
    }

    pub(super) fn growth_key(&mut self, key: Key) -> bool {
        let Some(view) = self.view3d.get_mut() else { return false };
        let Some(open) = &mut view.growing else { return false };
        let ratio = match key {
            Key::LeftBracket => 1.0 / 1.25,
            Key::RightBracket => 1.25,
            Key::Escape => {
                view.discard_growth();
                return true;
            }
            _ => return false,
        };
        open.brush.radius = (open.brush.radius * ratio).clamp(RADIUS.0, RADIUS.1);
        true
    }

    pub(super) fn slide_growth(&mut self, id: u8, x: f32) {
        let Some(open) = self.view3d.get_mut().as_mut().and_then(|view| view.growing.as_mut()) else { return };
        let Some((_, track)) = open.tracks.iter().find(|(which, _)| *which == id) else { return };
        let share = horizon_ui::look::parts::share_at(*track, x).clamp(0.0, 1.0);
        match id {
            SIZE => open.brush.radius = grown(RADIUS, share),
            STRENGTH => open.brush.strength = share,
            AMOUNT => open.recipe.amount = share,
            HEIGHT => open.recipe.height = share * HIGHEST,
            JOINTS => open.recipe.joints = share,
            TOP => open.recipe.top = share,
            DAMP => open.recipe.damp = share,
            _ => {}
        }
    }

    pub(in crate::engine) fn type_tool_number(&mut self, id: u8, text: &str) -> Result<(), &'static str> {
        let Some(open) = self.view3d.get_mut().as_mut().and_then(|view| view.growing.as_mut()) else {
            return self.type_cut_number(id, text);
        };
        if id == SEED {
            open.recipe.seed = text.trim().parse().map_err(|_| "Enter a whole seed number.")?;
            return Ok(());
        }
        let number = text.trim().trim_end_matches(['m', '%']).trim().parse::<f32>().ok()
            .filter(|value| value.is_finite()).ok_or("Enter a number.")?;
        let share = (number * 0.01).clamp(0.0, 1.0);
        match id {
            SIZE => open.brush.radius = (number * 0.5).clamp(RADIUS.0, RADIUS.1),
            STRENGTH => open.brush.strength = share,
            AMOUNT => open.recipe.amount = share,
            HEIGHT => open.recipe.height = number.clamp(0.0, HIGHEST),
            JOINTS => open.recipe.joints = share,
            TOP => open.recipe.top = share,
            DAMP => open.recipe.damp = share,
            _ => return Err("This field is no longer available."),
        }
        Ok(())
    }

    pub(super) fn press_growth(&mut self, part: Part) {
        let result = match part {
            Part::Press(GROW) => {
                if let Err(error) = self.grow_model() {
                    self.result(Err(error));
                }
                return;
            }
            Part::Press(CLEAR) => self.clear_growth(),
            part => {
                let Some(open) = self.view3d.get_mut().as_mut().and_then(|view| view.growing.as_mut()) else { return };
                match part {
                    Part::Pick(KIND, kind) if let Some(name) = KINDS.get(kind as usize) => open.select((*name).into()),
                    Part::Row(COAT, index) if let Some(coat) = open.coats.get(index) => open.select(coat.name.clone()),
                    Part::Pick(MODE, mode) if let Some(&mode) = MODES.get(mode as usize) => open.brush.mode = mode,
                    Part::Press(RESEED) => open.recipe.seed = open.recipe.seed.wrapping_add(1),
                    Part::Number(id) => {
                        let value = match id {
                            SIZE => format!("{:.2}", open.brush.radius * 2.0),
                            STRENGTH => format!("{:.0}", open.brush.strength * 100.0),
                            AMOUNT => format!("{:.0}", open.recipe.amount * 100.0),
                            HEIGHT => format!("{:.1}", open.recipe.height),
                            JOINTS => format!("{:.0}", open.recipe.joints * 100.0),
                            TOP => format!("{:.0}", open.recipe.top * 100.0),
                            DAMP => format!("{:.0}", open.recipe.damp * 100.0),
                            SEED => open.recipe.seed.to_string(),
                            _ => return,
                        };
                        self.begin_edit(super::super::Edit::ToolNumber(id), value);
                    }
                    _ => {}
                }
                return;
            }
        };
        self.result(result);
    }

    fn grow_model(&mut self) -> Result<(), String> {
        let (document, view) = self.document.as_mut().zip(self.view3d.get_mut().as_mut()).ok_or("Select a model.")?;
        let open = view.growing.as_ref().ok_or("Open Growth.")?;
        let index = document.at_path(&open.of).ok_or("The model is no longer here.")?;
        let fields = open.recipe.fields();
        if let Some(coat) = open.coat() {
            let before = document.source.clone();
            for (key, value) in fields {
                if let Err(error) = document.preview_field(index, Some(coat.index), key, value) {
                    document.cancel_edit(before);
                    return Err(error);
                }
            }
            document.finish_edit(before);
            self.result(Ok(()));
            return Ok(());
        }

        let kind = open.preset().ok_or("Choose a kind of growth.")?;
        let name = KINDS[kind];
        if document.part_name_taken(index, name) {
            return Err(format!("There is already a part named {name} on this model."));
        }

        let file = format!("growth/materials/{name}.material.hor");
        let surface = if kind == 2 { "stone" } else { "grass" };
        let color = COLORS[kind];
        let text = format!("material {name} {{ base_color: 0x{color:06x}, roughness: 0.97, surface: {surface} }}\n");
        let mut fields: Vec<_> = fields.into_iter().map(|(key, value)| format!("{key}: {value}")).collect();
        fields.push(format!("material: {}", document::quoted(&file)));
        if kind == 1 {
            fields.push("climbs: true".into());
        }
        let growth = format!("Growth3D {name} {{ {} }}", fields.join(", "));
        self.start_scene_change(SceneChange::Growth, move |root, draft, cancel| {
            draft.add_parts(index, &[growth])?;
            let relative = Path::new(&file);
            let path = project_file(root, relative)?;
            if path.exists() {
                return Ok(SceneFiles::default());
            }
            if cancel.is_stopped() {
                return Err("Growth preset canceled".into());
            }
            match save_project_file(root, relative, text.as_bytes(), |old| old.is_none())? {
                ProjectSave::Written => {
                    let change = FileChange { path, before: String::new(), after: text.clone() };
                    let material = NewMaterial { root: root.to_owned(), relative: file, text, keep: false };
                    // Capture the whole guard, so unwinding, cancellation and a stale scene roll the new file back.
                    let keep = move || {
                        let mut material = material;
                        material.keep = true;
                    };
                    Ok(SceneFiles { keep: Some(Box::new(keep)), changes: vec![change], ..SceneFiles::default() })
                }
                ProjectSave::Changed(_) => Err("The growth preset changed while it was being created. Try again.".into()),
            }
        });
        Ok(())
    }

    fn clear_growth(&mut self) -> Result<(), String> {
        self.refresh_growth_history();
        let (document, view) = self.document.as_mut().zip(self.view3d.get_mut().as_mut()).ok_or("Select a model.")?;
        let Some(coat) = view.growing.as_ref().and_then(Growing::coat).filter(|coat| !coat.look.painted.is_empty()) else { return Ok(()) };
        let (path, kind) = painted_parts(&coat.look.painted);
        let Some((file, mut base, from)) = source_paint(&view.library, document, &mut self.saves, path, 0.08)? else {
            return Ok(());
        };
        let Some(paint) = Arc::make_mut(&mut base).kinds.get_mut(kind) else { return Ok(()) };
        let mut patch = Patch::default();
        if Arc::make_mut(paint).clear(&mut patch) {
            let epoch = document.growth.change(path, file, base, next_revision(), from);
            let step = GrownStroke { path: path.into(), kind: kind.into(), patch, epoch };
            document.finish_stroke(document.source.clone(), Step::Grown(step.into()));
        }
        Ok(())
    }

    pub(super) fn begin_growth(&mut self, point: Vec2, area: Rect, erase: bool, smooth: bool) -> bool {
        self.refresh_growth_history();
        let Some((document, view)) = self.document.as_ref().zip(self.view3d.get_mut().as_mut()) else { return false };
        let Some(open) = &mut view.growing else { return false };
        if !open.is_ready() || open.stroke.is_some() {
            return false;
        }
        let Some((at, face)) = open.touch(view.stage.ray(point, area)) else { return false };
        let Some(coat) = open.coat() else { return false };
        let Some(index) = document.at_path(&open.of) else { return false };
        let world = &mut view.scene.world;
        let Some(cells) = world.resources.get::<Growths3D>().and_then(|growth| growth.cells(coat.id)) else { return false };
        let given = &coat.look.painted;
        let (path, kind) = if given.is_empty() {
            let shared = open.coats.iter().find_map(|other| {
                let (path, _) = painted_parts(&other.look.painted);
                (!path.is_empty()).then(|| path.to_owned())
            });
            let path = shared.unwrap_or_else(|| free_path(document, Kept::Growth, &document.entities[index].name, &view.library.root));
            (path, coat.name.clone())
        } else {
            let (path, kind) = painted_parts(given);
            (path.to_owned(), kind.to_owned())
        };
        let (file, mut base, from) = match source_paint(&view.library, document, &mut self.saves, &path, cells.size()) {
            Ok(Some(paint)) => paint,
            Ok(None) => return false,
            Err(error) => {
                self.result(Err(error));
                return false;
            }
        };
        let name = painted_name(&path, &kind);
        if base.size != cells.size() {
            let fitted = Arc::make_mut(&mut base);
            for paint in fitted.kinds.values_mut() {
                *paint = Arc::new(paint.fitted(fitted.size, cells));
            }
            fitted.size = cells.size();
        }
        let scale = open.place.to_scale_rotation_translation().0.abs().element_product().cbrt().max(1e-4);
        let mode = if erase { Mode::Remove } else if smooth { Mode::Smooth } else { open.brush.mode };
        let brush = Brush { mode, radius: open.brush.radius / scale, ..open.brush };
        let mut paint = base.kinds.get(&kind).cloned().unwrap_or_default();
        let mut patch = Patch::default();
        if !Arc::make_mut(&mut paint).dab(&cells.reach(at, face, brush.radius), &brush, &mut patch) {
            return false;
        }
        let (component, id) = (coat.index, coat.id);
        let size = cells.size();
        let original = given.clone();
        world.component_mut::<Growth3D>(id).expect("the selected growth is still in the scene").painted.clone_from(&name);
        world.resources.get_or_default::<Growths3D>().paint(&name, size, paint.clone(), Some(&patch));
        open.stroke = Some(Stroke { index, component, id, revision: document.revision(), original, name, file, from, base, paint, patch, brush, last: point });
        true
    }

    pub(super) fn paint_growth(&mut self, point: Vec2, area: Rect) {
        let Some(view) = self.view3d.get_mut() else { return };
        let Some(open) = &mut view.growing else { return };
        let Some(mut stroke) = open.stroke.take() else { return };
        if point.distance_squared(stroke.last) < 1.0 {
            open.stroke = Some(stroke);
            return;
        }
        let from = std::mem::replace(&mut stroke.last, point);
        let world = &mut view.scene.world;
        let growth = world.resources.get_or_default::<Growths3D>();
        if let Some(cells) = growth.cells(stroke.id) {
            let count = (from.distance(point) / 8.0).ceil().clamp(1.0, 20.0) as u32;
            let mut patch = Patch::default();
            let paint = Arc::make_mut(&mut stroke.paint);
            for step in 1..=count {
                let at = from.lerp(point, step as f32 / count as f32);
                if area.contains(at) && let Some((at, face)) = open.touch(view.stage.ray(at, area)) {
                    paint.dab(&cells.reach(at, face, stroke.brush.radius), &stroke.brush, &mut patch);
                }
            }
            if !patch.is_empty() {
                let size = cells.size();
                growth.paint(&stroke.name, size, stroke.paint.clone(), Some(&patch));
                stroke.patch.join(patch);
            }
        }
        open.stroke = Some(stroke);
    }

    pub(super) fn end_growth(&mut self, keep: bool) -> bool {
        let Some(view) = self.view3d.get_mut() else { return false };
        let Some(stroke) = view.growing.as_mut().and_then(|open| open.stroke.take()) else { return false };
        stroke.release(&mut view.scene.world);
        if keep && let Some(document) = self.document.as_mut().filter(|doc| doc.revision() == stroke.revision) {
            let (path, kind) = painted_parts(&stroke.name);
            if !document.growth.can_finish(path, &stroke.file, stroke.from) {
                self.result(Err(format!("{path} changed outside Hex. Wait for it to reload and paint again.")));
                return true;
            }
            let before = document.source.clone();
            let place = if stroke.original == stroke.name { Ok(()) } else {
                document.preview_field(stroke.index, Some(stroke.component), "painted", document::quoted(&stroke.name))
            };
            if place.is_ok() {
                let mut base = stroke.base;
                Arc::make_mut(&mut base).kinds.insert(kind.into(), stroke.paint);
                let epoch = document.growth.change(path, stroke.file, base, next_revision(), stroke.from);
                let step = GrownStroke { path: path.into(), kind: kind.into(), patch: stroke.patch, epoch };
                document.finish_stroke(before, Step::Grown(step.into()));
            }
            self.result(place);
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grow_creates_the_material_and_undo_takes_it_back_with_the_component() {
        let project = tempfile::tempdir().unwrap();
        let root = project.path();
        let source = "scene 3d\nentity Wall { Mesh3D mesh { asset: \"wall.gltf\" } }\n";
        let scene = root.join("House.scene.hor");
        std::fs::write(&scene, source).unwrap();
        let mut view = EngineWorkspaceView::new();
        view.document = Some(Document::parse(scene.clone(), source.into()).unwrap());
        view.project = Some(root.to_owned());
        let library = view.library_3d(root);
        *view.view3d.get_mut() = Some(Box::new(Viewport3D::new(library, &scene)));
        view.select(Some(0));
        view.open_growth();

        view.grow_model().unwrap();
        assert!(view.growth_preset_saving());
        view.finish_saves().unwrap();
        let material = root.join("growth/materials/moss.material.hor");
        assert!(material.is_file());
        assert!(view.document.as_ref().unwrap().source.contains("Growth3D moss"));
        assert_eq!(view.document.as_ref().unwrap().steps(), [true, false]);

        view.history(false);
        assert!(!material.exists());
        assert_eq!(view.document.as_ref().unwrap().source, source);
        view.history(true);
        assert!(material.is_file());
        assert!(view.document.as_ref().unwrap().source.contains("Growth3D moss"));

        let before = view.document.as_ref().unwrap().source.clone();
        let original_material = std::fs::read(&material).unwrap();
        // The tool stays open through Undo and Redo.
        view.draw_3d(None, &mut horizon::Frame::default());
        view.type_tool_number(AMOUNT, "65").unwrap();
        view.press_growth(Part::Press(GROW));
        let changed = &view.document.as_ref().unwrap().source;
        assert_eq!(changed.matches("Growth3D moss").count(), 1);
        assert!(changed.contains("amount: 0.6500"), "{changed}");
        view.history(false);
        assert_eq!(view.document.as_ref().unwrap().source, before);
        assert_eq!(std::fs::read(material).unwrap(), original_material);
    }

    #[test]
    fn growth_hint_names_preparation_steps_and_error_reasons() {
        let project = tempfile::tempdir().unwrap();
        let root = project.path();
        let scene = root.join("House.scene.hor");
        let setup = |source: &str| {
            std::fs::write(&scene, source).unwrap();
            let mut view = EngineWorkspaceView::new();
            view.document = Some(Document::parse(scene.clone(), source.into()).unwrap());
            view.project = Some(root.to_owned());
            let library = view.library_3d(root);
            *view.view3d.get_mut() = Some(Box::new(Viewport3D::new(library, &scene)));
            view.view_area.set(Rect::new(0.0, 0.0, 640.0, 360.0));
            view.select(Some(0));
            view.open_growth();
            view
        };

        let points = [Vec3::new(-1.0, 0.0, 0.0), Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 2.0, 0.0)];
        let mesh_bytes: Vec<_> = points.iter().flat_map(|p| p.to_array()).flat_map(f32::to_le_bytes).collect();
        std::fs::write(root.join("wall.bin"), &mesh_bytes).unwrap();
        std::fs::write(
            root.join("wall.gltf"),
            r#"{"asset":{"version":"2.0"},"scene":0,"scenes":[{"nodes":[0]}],
            "nodes":[{"mesh":0}],"meshes":[{"primitives":[{"attributes":{"POSITION":0}}]}],
            "buffers":[{"byteLength":36,"uri":"wall.bin"}],"bufferViews":[{"buffer":0,"byteLength":36}],
            "accessors":[{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3","min":[-1,0,0],"max":[1,2,0]}]}"#,
        ).unwrap();

        // Missing model file: initially preparing, then reports the cook error reason.
        let view = setup("scene 3d\nentity Wall { Mesh3D mesh { asset: \"missing.gltf\" }, Growth3D moss { amount: 0.5 } }\n");
        let mut frame = horizon::Frame::default();
        view.draw_3d(None, &mut frame);
        let first_hint = view.view3d.borrow().as_ref().unwrap().growing.as_ref().unwrap().hint().to_owned();
        assert!(
            first_hint == "Preparing model mesh..." || first_hint.starts_with("Can't read missing.gltf:"),
            "{first_hint}"
        );
        let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
        let final_hint = loop {
            let mut frame = horizon::Frame::default();
            view.draw_3d(None, &mut frame);
            let hint = view.view3d.borrow().as_ref().unwrap().growing.as_ref().unwrap().hint().to_owned();
            if hint.starts_with("Can't read missing.gltf:") {
                break hint;
            }
            assert!(std::time::Instant::now() < until, "expected cook error hint, stayed at: {hint}");
            std::thread::sleep(std::time::Duration::from_millis(5));
        };
        assert!(final_hint.contains("missing.gltf"), "{final_hint}");

        // Zero scale reports why painting is unavailable.
        let view = setup("scene 3d\nentity Wall { scale: (0, 0, 0), Mesh3D mesh { asset: \"wall.gltf\" }, Growth3D moss { amount: 0.5 } }\n");
        let wall_mesh = horizon::render3d::nanite::CollisionMesh {
            positions: Arc::from([[-1.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 2.0, 0.0]]),
            indices: Arc::from([[0, 1, 2]]),
            ..Default::default()
        };
        horizon::components3d::provide_collision(&mut view.view3d.borrow_mut().as_mut().unwrap().scene.world, &AssetPath::new("wall.gltf"), &wall_mesh);
        view.draw_3d(None, &mut horizon::Frame::default());
        assert_eq!(
            view.view3d.borrow().as_ref().unwrap().growing.as_ref().unwrap().hint(),
            "Can't paint: model scale is zero or invalid."
        );

        // Disabled Growth3D reports that the component is disabled.
        let view = setup("scene 3d\nentity Wall { Mesh3D mesh { asset: \"wall.gltf\" }, Growth3D moss { enabled: false, amount: 0.5 } }\n");
        horizon::components3d::provide_collision(&mut view.view3d.borrow_mut().as_mut().unwrap().scene.world, &AssetPath::new("wall.gltf"), &wall_mesh);
        view.draw_3d(None, &mut horizon::Frame::default());
        assert_eq!(
            view.view3d.borrow().as_ref().unwrap().growing.as_ref().unwrap().hint(),
            "Can't paint: Growth3D 'moss' is disabled."
        );
    }

    #[test]
    fn growth_state_changes_wake_immediately_and_steady_states_rest() {
        let project = tempfile::tempdir().unwrap();
        let root = project.path();
        let points = [Vec3::new(-1.0, 0.0, 0.0), Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 2.0, 0.0)];
        let mesh_bytes: Vec<_> = points.iter().flat_map(|p| p.to_array()).flat_map(f32::to_le_bytes).collect();
        std::fs::write(root.join("wall.bin"), &mesh_bytes).unwrap();
        std::fs::write(
            root.join("wall.gltf"),
            r#"{"asset":{"version":"2.0"},"scene":0,"scenes":[{"nodes":[0]}],
            "nodes":[{"mesh":0}],"meshes":[{"primitives":[{"attributes":{"POSITION":0}}]}],
            "buffers":[{"byteLength":36,"uri":"wall.bin"}],"bufferViews":[{"buffer":0,"byteLength":36}],
            "accessors":[{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3","min":[-1,0,0],"max":[1,2,0]}]}"#,
        ).unwrap();

        let scene = root.join("House.scene.hor");
        let setup = |source: &str| {
            std::fs::write(&scene, source).unwrap();
            let mut view = EngineWorkspaceView::new();
            view.document = Some(Document::parse(scene.clone(), source.into()).unwrap());
            view.project = Some(root.to_owned());
            let library = view.library_3d(root);
            *view.view3d.get_mut() = Some(Box::new(Viewport3D::new(library, &scene)));
            view.view_area.set(Rect::new(0.0, 0.0, 640.0, 360.0));
            view.select(Some(0));
            view.open_growth();
            view
        };

        // 1. Collision mesh finishes after the cover: state moves PreparingCollision -> Ready and wakes once at 0.0.
        let mut view = setup("scene 3d\nentity Wall { Mesh3D mesh { asset: \"wall.gltf\" }, Growth3D moss { amount: 0.5 } }\n");
        let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
        loop {
            view.draw_3d(None, &mut horizon::Frame::default());
            if view.view3d.borrow().as_ref().unwrap().growing.as_ref().unwrap().is_ready() {
                break;
            }
            assert!(std::time::Instant::now() < until, "growth never became ready");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        {
            let doc = view.document.as_ref().unwrap();
            let viewport = view.view3d.get_mut().as_mut().unwrap();
            viewport.growing.as_mut().unwrap().state = SurfaceState::PreparingCollision;
            let mut frame = horizon::Frame::default();
            viewport.update_growth(doc, &[0], &mut frame);
            assert!(viewport.growing.as_ref().unwrap().is_ready());
            assert_eq!(frame.wake_after, Some(0.0));

            // Steady Ready state does not request another frame from update_growth.
            let mut steady = horizon::Frame::default();
            viewport.update_growth(doc, &[0], &mut steady);
            assert_eq!(steady.wake_after, None);
        }

        // 2. Scale set to 0 and Mesh3D disabled each wake at 0.0 once, then rest.
        view.document.as_mut().unwrap().write_field(0, None, "scale", "(0, 0, 0)".into()).unwrap();
        let mut frame = horizon::Frame::default();
        view.draw_3d(None, &mut frame);
        assert_eq!(
            view.view3d.borrow().as_ref().unwrap().growing.as_ref().unwrap().hint(),
            "Can't paint: model scale is zero or invalid."
        );
        assert_eq!(frame.wake_after, Some(0.0));
        {
            let doc = view.document.as_ref().unwrap();
            let viewport = view.view3d.get_mut().as_mut().unwrap();
            let mut steady = horizon::Frame::default();
            viewport.update_growth(doc, &[0], &mut steady);
            assert_eq!(steady.wake_after, None);
        }

        view.document.as_mut().unwrap().write_field(0, Some(0), "enabled", "false".into()).unwrap();
        let mut frame = horizon::Frame::default();
        view.draw_3d(None, &mut frame);
        assert_eq!(
            view.view3d.borrow().as_ref().unwrap().growing.as_ref().unwrap().hint(),
            "Can't paint: Mesh3D is disabled."
        );
        assert_eq!(frame.wake_after, Some(0.0));
        {
            let doc = view.document.as_ref().unwrap();
            let viewport = view.view3d.get_mut().as_mut().unwrap();
            let mut steady = horizon::Frame::default();
            viewport.update_growth(doc, &[0], &mut steady);
            assert_eq!(steady.wake_after, None);
        }

        // 3. Model fails to cook: state moves LoadingModel -> Error and wakes at 0.0 once, then rests.
        let mut missing = setup("scene 3d\nentity Wall { Mesh3D mesh { asset: \"missing_model.gltf\" }, Growth3D moss { amount: 0.5 } }\n");
        missing.draw_3d(None, &mut horizon::Frame::default());
        let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
        loop {
            if missing.view3d.borrow().as_ref().unwrap().library.models.borrow().fault("missing_model.gltf").is_some() {
                break;
            }
            assert!(std::time::Instant::now() < until, "missing model never failed to cook");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        {
            let doc = missing.document.as_ref().unwrap();
            let viewport = missing.view3d.get_mut().as_mut().unwrap();
            viewport.growing.as_mut().unwrap().state = SurfaceState::LoadingModel;
            let mut frame = horizon::Frame::default();
            viewport.update_growth(doc, &[0], &mut frame);
            assert!(viewport.growing.as_ref().unwrap().hint().starts_with("Can't read missing_model.gltf:"));
            assert_eq!(frame.wake_after, Some(0.0));

            let mut steady = horizon::Frame::default();
            viewport.update_growth(doc, &[0], &mut steady);
            assert_eq!(steady.wake_after, None);
        }
    }

    #[test]
    fn long_growth_error_plate_stays_inside_narrow_viewport() {
        use horizon_graphics::Font;
        use horizon_ui::overlay::{Plate, PlateCorner, SceneOverlay};

        let mut overlay: SceneOverlay<u8> = SceneOverlay::default();
        let long = "Can't read models/very/long/nested/directory/HouseWithVeryLongAssetName.gltf: the file does not exist or could not be opened on disk.";
        overlay.plates.push(Plate::new(PlateCorner::BottomLeft).line(long));
        let narrow = Rect::new(10.0, 20.0, 260.0, 180.0);
        overlay.lay(&Font::ui(), narrow);
        let top = overlay.foot(PlateCorner::BottomLeft);
        assert!(top >= narrow.y && top < narrow.bottom(), "plate should sit inside narrow viewport: top={top}");
    }
}
