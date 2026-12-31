//! Regional cuts share the Break panel with the whole-model tool.

use std::any::TypeId;
use std::cell::OnceCell;
use std::path::Path;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::Instant;

use glam::{Affine3A, Vec2, Vec3};
use horizon::assets3d::{AssetPath, BakeState, CutModel, CutsOf, MadeMesh, Whole, cut_state};
use horizon::blockout3d::pieces::{MASONRY_MAX, MASONRY_MIN, RegionShape, Removed};
use horizon::components3d::{Breakable3D, Cut3D, CutRemoved3D, Mesh3D, PrototypeBlock3D, block_tree, cuts_of, ruin_of};
use horizon::render3d::nanite::CollisionMesh;
use horizon::scene::{ComponentId, EntityId};
use horizon::scene_view::CameraSight;
use horizon_core::Rect;
use horizon_input::{Key, Modifiers};
use horizon_ui::{ContextMenuEntry, Cursor, Theme};
use horizon_ui::overlay::{Form, Handle, HandleForm, Knob, Shape};

use super::super::super::cutting::{self, CUT};
use super::super::super::document::Document;
use super::super::super::library3d::Library3D;
use super::super::super::scene_change::{SceneChange, SceneFiles};
use super::super::super::world3d::DocumentWorld3D;
use super::super::ground::meets;
use super::super::{Grasp, Hold, OverScene, Viewport3D};
use super::super::measure::Measurer;
use super::{Breaking, COUNT, EngineWorkspaceView, INTERIOR, LOADING, Line, Part, THICK, grown, number, pipeline, share_of, stem_of};

const AREA: u8 = 80;
const SHAPE: u8 = 81;
const PLACE: u8 = 82;
const SIZE_X: u8 = 83;
const SIZE_Y: u8 = 84;
const SIZE_Z: u8 = 85;
const JAGGED: u8 = 86;
const REMOVED: u8 = 87;
const THICKNESS: u8 = 88;
const CHUNKS: u8 = 89;
const SEED: u8 = 90;
pub(super) const ADD: u8 = 91;
const REMOVE_CUT: u8 = 92;
const NEW: u8 = 93;
const STATUS: u8 = 96;
pub(in crate::engine) const SAVED_FIRST: u8 = 97;
const SAVED_ROWS: usize = 3;
const SUPPORT_WIDTH: u8 = 100;
pub(super) const APPLY_ALL: u8 = 101;
const ADVANCED: u8 = 108;
const MASONRY: u8 = 109;
const MASONRY_X: u8 = 110;
const MASONRY_Y: u8 = 111;
const MASONRY_Z: u8 = 112;
const BRICK_STEP: (f32, f32) = (MASONRY_MIN, MASONRY_MAX);

#[derive(Clone, Copy)]
enum Edit {
    Draft,
    Remove,
    ApplyAll,
}
const MOST_SUPPORT: f32 = 1.0;
const SIZE: (f32, f32) = (0.05, 30.0);
const SHAPES: [RegionShape; 3] = [RegionShape::Sphere, RegionShape::Box, RegionShape::Stroke];
const SHAPE_NAMES: [&str; 3] = ["Sphere", "Box", "Stroke"];
const AREAS: [&str; 2] = ["Whole Model", "Region"];
const BEHAVIOR: [&str; 2] = ["Vanish", "Rubble"];

struct SizeKnob {
    id: u8,
    axis: usize,
    at: Vec2,
    direction: Vec2,
    metres: f32,
    knob: Knob,
}

struct DraftPreview {
    revision: u64,
    cut: Cut3D,
    selected: Option<String>,
    changed: Instant,
    asked: bool,
}

struct Sizing {
    handle: SizeKnob,
    from: Vec2,
    before: Vec3,
}

#[derive(Default)]
pub(super) struct Regions {
    pub(super) active: bool,
    draft: Cut3D,
    placed: bool,
    advanced: bool,
    sizing: Option<Sizing>,
    preview: Option<DraftPreview>,
    picking: bool,
    stroke_started: bool,
    mesh: Option<Arc<CollisionMesh>>,
    triangles: Vec<[Vec3; 3]>,
    saved: Vec<(String, Cut3D)>,
    selected: Option<String>,
    first: usize,
    list_focused: bool,
    wheel: f32,
    pub(super) writing: bool,
    error: Option<String>,
    note: Option<String>,
    bake: Option<BakeState>,
    not_applied: bool,
    checking: Option<Receiver<BakeState>>,
    changed: Option<Instant>,
    pub(super) unused: super::unused::Files,
}

pub(super) fn area(region: bool) -> Line {
    if region {
        Line::NamedPick(AREA, "Area", &AREAS, 1, "Area of the break")
    } else {
        Line::Pick(AREA, &AREAS, 0, "Area of the break")
    }
}

impl Regions {
    pub(super) fn read(&mut self, document: &Document, index: usize, scene: &DocumentWorld3D) {
        self.mesh = None;
        self.triangles.clear();
        self.checking = None;
        self.changed = Some(Instant::now());
        self.unused.refresh();
        let components = scene.components_of(document, index);
        let previous = self.selected.as_ref().and_then(|name| {
            self.saved.iter().find(|(known, _)| name == known).map(|(_, cut)| cut.clone())
        });
        self.saved = document.entities[index]
            .components
            .iter()
            .zip(components)
            .filter_map(|(part, id)| Some((part.name.clone(), scene.world.component::<Cut3D>(id?)?.clone())))
            .collect();
        if self.saved.is_empty() {
            self.bake = None;
            self.not_applied = false;
        }
        self.first = self.first.min(self.last_first());
        if let Some(at) = self.selected_row() {
            let cut = &self.saved[at].1;
            if previous.as_ref() != Some(cut) {
                self.draft = cut.clone();
                self.placed = true;
                self.picking = false;
                self.reveal(at);
            }
        } else if self.selected.is_some() {
            self.fresh();
        }
    }

    pub(super) fn follow_bake(&mut self, root: &Path, scene: &DocumentWorld3D, id: EntityId) -> Option<f32> {
        if let Some(checking) = &self.checking {
            self.bake = Some(match checking.try_recv() {
                Ok(bake) => bake,
                Err(TryRecvError::Empty) => return Some(LOADING),
                Err(TryRecvError::Disconnected) => BakeState::Missing,
            });
            self.checking = None;
            return Some(0.0);
        }
        if self.saved.is_empty() || self.writing {
            return None;
        }
        let since = self.changed?;
        if since.elapsed() < super::REST {
            return Some(LOADING);
        }
        self.changed = None;
        let entity = scene.world.entity(id)?;
        let mesh = entity.enabled_components::<Mesh3D>().next().map(|mesh| &mesh.asset);
        let cut = entity.enabled_components::<Cut3D>().next();
        self.not_applied = cut.is_some_and(|cut| cut.baked.is_empty());
        let Some(cut) = cut else {
            let still_baked = mesh.is_some_and(|mesh| self.saved.iter().any(|(_, cut)| cut.baked == *mesh));
            self.bake = Some(if still_baked { BakeState::Outdated } else { BakeState::UpToDate });
            return Some(0.0);
        };
        let Some(recipe) = cuts_of(&scene.world, id).filter(|_| mesh == Some(&cut.baked) && !cut.baked.is_empty()) else {
            self.bake = Some(if cut.baked.is_empty() { BakeState::Missing } else { BakeState::Outdated });
            return Some(0.0);
        };
        let ruin = ruin_of(&scene.world, id);
        let (tell, answer) = channel();
        let root = root.to_owned();
        let baked = cut.baked.clone();
        let work = move || {
            let state = match ruin {
                Some((base, ruin)) => match CutModel::ruin_cuts_of(&root, &base, &ruin) {
                    Ok(combined) => cut_state(&root, &combined, &baked),
                    Err(_) => BakeState::Missing,
                },
                None => cut_state(&root, &recipe, &baked),
            };
            _ = tell.send(state);
        };
        if std::thread::Builder::new().name("hex-cut-bake-check".into()).spawn(work).is_ok() {
            self.checking = Some(answer);
            Some(LOADING)
        } else {
            self.bake = Some(BakeState::Missing);
            Some(0.0)
        }
    }

    pub(super) fn wants_placement(&self) -> bool {
        self.active && self.picking && !self.writing && !self.unused.reviewing()
    }

    pub(super) fn follow_preview(&mut self, view: &mut Viewport3D, document: &Document, index: usize, id: EntityId) -> Option<f32> {
        if view.ruining.is_some() {
            return None;
        }
        let saved = self.selected.as_ref().and_then(|name| self.saved.iter().find(|(known, _)| known == name));
        let unchanged = saved.is_some_and(|(_, cut)| *cut == self.draft);
        if !self.placed || self.writing || self.unused.reviewing() || unchanged {
            self.preview = None;
            view.set_cut_draft(None);
            return None;
        }
        let revision = document.revision();
        let new = self.preview.as_ref().is_none_or(|old| old.revision != revision || old.cut != self.draft || old.selected != self.selected);
        if new {
            self.preview = Some(DraftPreview { revision, cut: self.draft.clone(), selected: self.selected.clone(), changed: Instant::now(), asked: false });
            view.set_cut_draft(None);
        }
        let preview = self.preview.as_mut()?;
        if preview.asked {
            return None;
        }
        if preview.changed.elapsed() < super::REST || view.hold.is_some() {
            return Some(LOADING);
        }
        preview.asked = true;
        let recipe = cut_draft(view, document, index, id, preview);
        view.set_cut_draft(recipe);
        Some(0.0)
    }

    pub(super) fn placement_hint(&self) -> Option<&'static str> {
        if !self.active || self.writing || self.unused.reviewing() {
            return None;
        }
        Some(if self.wants_placement() {
            if self.draft.shape == RegionShape::Stroke {
                "Drag across the model to mark the cut."
            } else {
                "Drag the region onto a corner, an edge or a wall. Everything outside stays as it is."
            }
        } else if self.placed && self.draft.shape != RegionShape::Stroke {
            "Drag a handle to resize the cut. Use Place Region to move it."
        } else {
            "Choose a cut to edit it, or use Place Region to make another."
        })
    }

    fn fresh(&mut self) {
        self.selected = None;
        self.sizing = None;
        self.placed = false;
        self.picking = false;
        self.draft.points.clear();
        self.error = None;
    }

    fn selected_row(&self) -> Option<usize> {
        let name = self.selected.as_ref()?;
        self.saved.iter().position(|(saved, _)| saved == name)
    }

    fn last_first(&self) -> usize {
        self.saved.len().saturating_sub(SAVED_ROWS)
    }

    fn reveal(&mut self, index: usize) {
        self.first = self.first.clamp(index.saturating_sub(SAVED_ROWS - 1), index).min(self.last_first());
    }

    fn select(&mut self, index: usize) {
        if let Some((name, cut)) = self.saved.get(index) {
            self.selected = Some(name.clone());
            self.draft = cut.clone();
            self.placed = true;
            self.picking = false;
            self.error = None;
            self.sizing = None;
            self.reveal(index);
        }
    }

    fn scroll(&mut self, rows: f32) {
        self.wheel += rows;
        let steps = self.wheel.trunc() as isize;
        self.wheel = self.wheel.fract();
        self.first = self.first.saturating_add_signed(steps).min(self.last_first());
    }

    pub(super) fn set_interior(&mut self, name: &str) {
        self.draft.interior = AssetPath::new(name);
    }

    pub(super) fn lines(&self) -> Vec<Line> {
        if self.unused.reviewing() {
            let mut lines = vec![Line::Title("Unused Cut Files")];
            self.unused.lines(&mut lines);
            return lines;
        }
        let mut lines = vec![Line::Title("Break"), area(true)];
        if let Some(why) = &self.error {
            lines.push(Line::Note(why.clone()));
        }
        let cut = &self.draft;
        let shape = SHAPES.iter().position(|known| *known == cut.shape).unwrap_or(0);
        lines.push(Line::NamedPick(SHAPE, "Shape", &SHAPE_NAMES, shape, "Region shape"));
        let size = |id, name, value| Line::Number(id, name, format!("{} m", number(value)), share_of(SIZE, value), "Size of the removed region");
        match cut.shape {
            RegionShape::Sphere => lines.push(size(SIZE_X, "Size", cut.size.x)),
            RegionShape::Stroke => lines.push(size(SIZE_X, "Width", cut.size.x)),
            RegionShape::Box => lines.extend([
                size(SIZE_X, "Width", cut.size.x),
                size(SIZE_Y, "Height", cut.size.y),
                size(SIZE_Z, "Depth", cut.size.z),
            ]),
        }
        lines.push(Line::Number(JAGGED, "Jaggedness", format!("{:.0}%", cut.jaggedness * 100.0), cut.jaggedness, "Roughness of the fracture surface"));
        let inside = if cut.interior.is_empty() { "From Surface" } else { stem_of(cut.interior.as_str()) };
        lines.push(Line::Menu(INTERIOR, "Inside", inside.to_owned(), "Texture of the fracture surface"));
        lines.push(Line::Section(""));
        let rubble = cut.removed == CutRemoved3D::Rubble;
        let follows_bricks = cut.shape != RegionShape::Stroke && cut.masonry.min_element() > 0.0;
        lines.push(Line::NamedPick(REMOVED, "Pieces", &BEHAVIOR, usize::from(rubble), "What becomes of the removed part"));
        if rubble && !follows_bricks {
            lines.push(Line::Number(CHUNKS, "Chunks", cut.chunks.to_string(), share_of(COUNT, cut.chunks as f32), "Approximate number of rubble pieces"));
        }
        lines.push(Line::NumberAction { which: SEED, name: "Seed", value: cut.seed.to_string(), action: SEED, label: "Reseed" });
        if !self.saved.is_empty() {
            lines.push(Line::Section("Cuts"));
            let rows = self.saved.iter().enumerate().skip(self.first).take(SAVED_ROWS).map(|(index, (name, cut))| {
                let is_bricks = cut.shape != RegionShape::Stroke && cut.masonry.min_element() > 0.0;
                let result = if cut.removed == CutRemoved3D::Rubble {
                    if is_bricks { "Bricks".to_owned() } else { format!("{} chunks", cut.chunks) }
                } else {
                    "Vanish".to_owned()
                };
                let label = cut_label(name, index);
                let shape = SHAPES.iter().position(|shape| *shape == cut.shape).unwrap_or(0);
                (format!("{label}, {}  \u{b7}  {result}", SHAPE_NAMES[shape]), self.selected.as_ref() == Some(name))
            }).collect();
            lines.push(Line::Choices { which: SAVED_FIRST, first: self.first, total: self.saved.len(), rows });
        }
        lines.push(Line::Switch(PLACE, if cut.shape == RegionShape::Stroke { "Draw Stroke" } else { "Place Region" }, self.picking, "Place the cut in the viewport"));
        lines.push(Line::Add(ADVANCED, if self.advanced { "Hide Advanced" } else { "Advanced" }, "Thickness, support, and brick course settings"));
        if self.advanced {
            lines.push(Line::Number(THICKNESS, "Thickness", format!("{} m", number(cut.thickness)), share_of(THICK, cut.thickness), "Thickness of flat surfaces where they break"));
            lines.push(Line::Number(SUPPORT_WIDTH, "Support Width", format!("{} m", number(cut.support_width)), (cut.support_width / MOST_SUPPORT).clamp(0.0, 1.0), "Narrow supports break away. Wider supports can fail under load."));
            if cut.shape != RegionShape::Stroke {
                lines.push(Line::Switch(MASONRY, "Follow Bricks", follows_bricks, "Step the cut edge and rubble along brick courses (adjust masonry_origin in Inspector to align joints)"));
                if follows_bricks {
                    let brick = |id, name, value| Line::Number(id, name, format!("{} m", number(value)), share_of(BRICK_STEP, value), "Masonry joint spacing in meters (0.025 to 0.6 m)");
                    lines.push(brick(MASONRY_X, "Brick Width", cut.masonry.x));
                    lines.push(brick(MASONRY_Y, "Course Height", cut.masonry.y));
                    lines.push(brick(MASONRY_Z, "Brick Depth", cut.masonry.z));
                }
            }
        }
        if let Some(note) = &self.note {
            lines.push(Line::Note(note.clone()));
        }
        match self.bake {
            Some(BakeState::UpToDate) => lines.push(Line::Said(STATUS, "Up to date".into(), "")),
            Some(BakeState::Outdated) => lines.push(Line::Note("Outdated. The model or the cuts have changed.".into())),
            Some(BakeState::Missing) if self.not_applied => lines.push(Line::Note("Not applied yet.".into())),
            Some(BakeState::Missing) => lines.push(Line::Note("The file is missing or can't be read.".into())),
            None => {}
        }
        self.unused.lines(&mut lines);
        let mut buttons = Vec::new();
        if self.selected.is_some() {
            buttons.push((NEW, "New".into(), "Start another region"));
            buttons.push((REMOVE_CUT, "Remove Cut".into(), "Remove the selected cut"));
        }
        let primary = if self.placed {
            let name = if self.selected.is_some() { "Apply" } else { "Add Cut" };
            buttons.push((ADD, name.into(), "Bake the cuts into a model"));
            Some(ADD)
        } else if matches!(self.bake, Some(BakeState::Outdated | BakeState::Missing)) {
            buttons.push((APPLY_ALL, "Apply Cuts".into(), "Bake all enabled cuts"));
            Some(APPLY_ALL)
        } else {
            None
        };
        if self.writing {
            lines.push(Line::Progress("Applying cuts\u{2026} Press Esc to stop."));
        }
        if !buttons.is_empty() {
            lines.push(Line::Footer(buttons, primary));
        }
        lines
    }

    fn number(&self, which: u8) -> Option<String> {
        let cut = &self.draft;
        Some(match which {
            SIZE_X => number(cut.size.x),
            SIZE_Y => number(cut.size.y),
            SIZE_Z => number(cut.size.z),
            JAGGED => number(cut.jaggedness * 100.0),
            THICKNESS => number(cut.thickness),
            SUPPORT_WIDTH => number(cut.support_width),
            MASONRY_X => number(cut.masonry.x),
            MASONRY_Y => number(cut.masonry.y),
            MASONRY_Z => number(cut.masonry.z),
            CHUNKS => cut.chunks.to_string(),
            SEED => cut.seed.to_string(),
            _ => return None,
        })
    }

    fn set_number(&mut self, which: u8, text: &str) -> Result<(), &'static str> {
        let text = text.trim();
        let cut = &mut self.draft;
        if matches!(which, SEED | CHUNKS) {
            let whole = text.parse::<u32>().map_err(|_| "Enter a whole number.")?;
            if which == SEED {
                cut.seed = whole;
            } else {
                cut.chunks = whole.clamp(COUNT.0 as u32, COUNT.1 as u32);
            }
            return Ok(());
        }
        let value = text.parse::<f32>().ok().filter(|value| value.is_finite()).ok_or("Enter a number.")?;
        match which {
            SIZE_X if cut.shape == RegionShape::Sphere => cut.size = Vec3::splat(value.clamp(SIZE.0, SIZE.1)),
            SIZE_X => cut.size.x = value.clamp(SIZE.0, SIZE.1),
            SIZE_Y => cut.size.y = value.clamp(SIZE.0, SIZE.1),
            SIZE_Z => cut.size.z = value.clamp(SIZE.0, SIZE.1),
            JAGGED => cut.jaggedness = (value / 100.0).clamp(0.0, 1.0),
            THICKNESS => cut.thickness = value.clamp(THICK.0, THICK.1),
            SUPPORT_WIDTH => cut.support_width = value.clamp(0.0, MOST_SUPPORT),
            MASONRY_X => cut.masonry.x = value.clamp(BRICK_STEP.0, BRICK_STEP.1),
            MASONRY_Y => cut.masonry.y = value.clamp(BRICK_STEP.0, BRICK_STEP.1),
            MASONRY_Z => cut.masonry.z = value.clamp(BRICK_STEP.0, BRICK_STEP.1),
            _ => return Err("This field is no longer available."),
        }
        Ok(())
    }

    pub(super) fn slide(&mut self, which: u8, share: f32) {
        let size = number(grown(SIZE, share)).parse().unwrap_or(SIZE.0);
        let cut = &mut self.draft;
        match which {
            SIZE_X if cut.shape == RegionShape::Sphere => cut.size = Vec3::splat(size),
            SIZE_X => cut.size.x = size,
            SIZE_Y => cut.size.y = size,
            SIZE_Z => cut.size.z = size,
            JAGGED => cut.jaggedness = (share * 100.0).round() / 100.0,
            THICKNESS => cut.thickness = grown(THICK, share),
            SUPPORT_WIDTH => cut.support_width = (share.clamp(0.0, 1.0) * MOST_SUPPORT * 100.0).round() / 100.0,
            MASONRY_X => cut.masonry.x = grown(BRICK_STEP, share),
            MASONRY_Y => cut.masonry.y = grown(BRICK_STEP, share),
            MASONRY_Z => cut.masonry.z = grown(BRICK_STEP, share),
            CHUNKS => cut.chunks = grown(COUNT, share).round() as u32,
            _ => {}
        }
    }

    fn size_knobs(&self, place: Affine3A, sight: &CameraSight) -> Vec<SizeKnob> {
        if !self.active || !self.placed || self.writing || self.unused.reviewing() {
            return Vec::new();
        }
        let cut = self.draft.cut().region;
        let center = place.transform_point3(cut.center);
        let Some(origin) = sight.on_screen(center) else { return Vec::new() };
        let (_, rotation, _) = place.to_scale_rotation_translation();
        let turn = rotation * cut.rotation;
        let camera = sight.camera().rotation();
        let directions: Vec<_> = match cut.shape {
            RegionShape::Sphere => [Vec3::X, Vec3::NEG_X, Vec3::Y, Vec3::NEG_Y].map(|way| (0, camera * way, Knob::Round)).into(),
            RegionShape::Box => Vec3::AXES.into_iter().enumerate().flat_map(|(i, axis)| {
                let direction = turn * axis;
                [(i, direction, Knob::Square), (i, -direction, Knob::Square)]
            }).collect(),
            RegionShape::Stroke => return Vec::new(),
        };
        let mut knobs: Vec<_> = directions.into_iter().enumerate().filter_map(|(id, (axis, way, knob))| {
            let spot = center + way * (cut.size[axis] * 0.5);
            let at = sight.on_screen(spot)?;
            let arm = at - origin;
            let length = arm.length();
            (length >= 6.0 && sight.area().contains(at)).then_some((sight.depth(spot), SizeKnob {
                id: id as u8, axis, at, direction: arm / length, metres: cut.size[axis] / length, knob,
            }))
        }).collect();
        knobs.sort_by(|a, b| b.0.total_cmp(&a.0));
        knobs.into_iter().map(|(_, knob)| knob).collect()
    }

    pub(super) fn lay_size_knobs(&self, over: &mut OverScene, place: Affine3A, sight: &CameraSight, theme: &Theme) {
        for knob in self.size_knobs(place, sight) {
            over.handles.push(Handle {
                id: Grasp::CutSize(knob.id),
                name: "Resize cut".into(),
                form: HandleForm::Knob { at: knob.at, knob: knob.knob, size: 5.0 },
                ink: theme.accent,
                cursor: Cursor::Grab,
            });
        }
        if let Some(sizing) = &self.sizing {
            over.held = Some(Grasp::CutSize(sizing.handle.id));
        }
    }

    pub(super) fn shapes(&self, place: Affine3A, theme: &Theme) -> Vec<Shape> {
        let draw = |cut: &Cut3D| {
            let cut = cut.cut().region;
            let center = place.transform_point3(cut.center);
            let (_, turn, _) = place.to_scale_rotation_translation();
            let orient = Affine3A::from_rotation_translation(turn * cut.rotation, center);
            let half = cut.size * 0.5;
            match cut.shape {
                RegionShape::Sphere => vec![Form::Ellipsoid { place: orient, half }],
                RegionShape::Box => vec![Form::Box { place: orient, half }],
                RegionShape::Stroke => {
                    let points: Vec<_> = cut.points.iter().map(|point| place.transform_point3(*point)).collect();
                    if let [at] = points.as_slice() {
                        vec![Form::Ellipsoid {
                            place: Affine3A::from_translation(*at),
                            half: Vec3::splat(half.x),
                        }]
                    } else {
                        points
                            .windows(2)
                            .map(|pair| Form::Capsule {
                                ends: [pair[0], pair[1]],
                                radius: half.x,
                            })
                            .collect()
                    }
                }
            }
        };
        let mut shapes: Vec<_> = self
            .saved
            .iter()
            .filter(|(name, _)| self.selected.as_ref() != Some(name))
            .flat_map(|(_, cut)| draw(cut).into_iter().map(|form| Shape::new(form).lined(1.0, horizon_ui::look::tool_rows::passive_outline(theme))))
            .collect();
        if self.placed {
            shapes.extend(draw(&self.draft).into_iter().map(|form| Shape::new(form).lined(2.0, theme.accent)));
        }
        shapes
    }
}

fn cut_draft(
    view: &Viewport3D, document: &Document, index: usize, id: EntityId, preview: &DraftPreview,
) -> Option<(ComponentId, Arc<MadeMesh>)> {
    let world = &view.scene.world;
    let entity = world.entity(id)?;
    let mesh = entity.component_infos().find(|part| part.enabled && part.type_id == TypeId::of::<Mesh3D>())
        .and_then(|part| world.component::<Mesh3D>(part.id).filter(|mesh| !mesh.asset.is_empty()).map(|mesh| (part.id, &mesh.asset)));
    let component = mesh.map(|(part, _)| part).or_else(|| {
        entity.component_infos().find(|part| part.enabled && part.type_id == TypeId::of::<PrototypeBlock3D>()).map(|part| part.id)
    })?;
    let mut of = if let Some(of) = cuts_of(world, id) {
        of
    } else {
        let of = match mesh {
            Some((_, asset)) => Whole::Model(asset.clone()),
            None => Whole::Block(block_tree(world, id)?),
        };
        let (scale, _, _) = world.world_matrix(id)?.to_scale_rotation_translation();
        CutsOf { of, cuts: Vec::new(), repair: None, scale: scale.abs(), support_up: Vec3::Y }
    };
    let proposed = preview.cut.cut();
    if let Some(name) = &preview.selected {
        let part = document.entities[index].components.iter().position(|part| part.kind == CUT && &part.name == name)?;
        let id = view.scene.components_of(document, index).get(part).copied().flatten()?;
        let at = entity.component_infos().filter(|part| part.enabled && part.type_id == TypeId::of::<Cut3D>()).position(|part| part.id == id)?;
        *of.cuts.get_mut(at)? = proposed;
    } else {
        of.cuts.push(proposed);
    }
    // The draft shows the hole itself. Settling and support checks run once when the cut is applied.
    for cut in &mut of.cuts {
        cut.region.removed = Removed::Vanish;
        cut.region.support_width = None;
    }
    of.repair = Some(of.repair.unwrap_or(0.001).max(preview.cut.thickness).min(10.0));
    Some((component, Arc::new(MadeMesh::CutDraft(Box::new(of)))))
}

fn cut_label(name: &str, index: usize) -> String {
    if name.strip_prefix("cut3D").is_some_and(|tail| tail.chars().all(|ch| ch.is_ascii_digit())) {
        format!("Cut {}", index + 1)
    } else {
        name.to_owned()
    }
}

impl EngineWorkspaceView {
    fn cut_list_mut(&mut self) -> Option<&mut Regions> {
        let view = self.view3d.get_mut().as_mut()?;
        if view.tool_stands.is_folded {
            return None;
        }
        let state = &mut view.breaking.as_mut()?.region;
        (state.active && !state.writing && !state.unused.reviewing()).then_some(state)
    }

    pub(in crate::engine) fn focus_cut_list(&mut self, focused: bool) {
        if let Some(state) = self.view3d.get_mut().as_mut().and_then(|view| view.breaking.as_mut()).map(|open| &mut open.region) {
            state.list_focused = focused;
        }
    }

    pub(in crate::engine) fn scroll_cut_list(&mut self, rows: f32) -> bool {
        let Some(state) = self.cut_list_mut() else { return false };
        if rows == 0.0 || (rows < 0.0 && state.first == 0) || (rows > 0.0 && state.first == state.last_first()) {
            state.wheel = 0.0;
            return false;
        }
        state.list_focused = true;
        state.scroll(rows);
        true
    }

    fn step_cut_list(&mut self, down: bool) {
        let Some(state) = self.cut_list_mut().filter(|state| !state.saved.is_empty()) else { return };
        let selected = state.selected_row();
        let at = selected.map_or(state.first, |at| {
            if down { (at + 1).min(state.saved.len() - 1) } else { at.saturating_sub(1) }
        });
        if selected != Some(at) {
            state.select(at);
        }
    }

    pub(in crate::engine) fn cut_list_key(&mut self, key: Key, modifiers: Modifiers) -> bool {
        let focused = self.view3d.get_mut().as_ref().and_then(|view| view.breaking.as_ref())
            .is_some_and(|open| open.region.active && open.region.list_focused);
        if !focused {
            return false;
        }
        let primary = modifiers.primary();
        let unmodified = !primary && !modifiers.alt && !modifiers.shift;
        let action = match key {
            Key::Up | Key::Down if unmodified => {
                self.step_cut_list(key == Key::Down);
                return true;
            }
            Key::F2 if unmodified => "rename",
            Key::D if primary && !modifiers.alt && !modifiers.shift => "duplicate",
            Key::Delete if unmodified => "delete",
            Key::F2 | Key::Delete => return true,
            _ => return false,
        };
        if let Some(name) = self.cut_list_mut().and_then(|state| state.selected.clone()) {
            self.act_on_named_cut(action, &name);
        }
        true
    }

    pub(in crate::engine) fn cut_row_menu(&self, row: usize) -> Vec<ContextMenuEntry> {
        let view = self.view3d.borrow();
        let Some(state) = view.as_ref().and_then(|view| view.breaking.as_ref()).map(|open| &open.region)
            .filter(|state| state.active && !state.writing) else { return Vec::new() };
        let Some((name, _)) = state.saved.get(row) else { return Vec::new() };
        let menu = |action, label, shortcut| ContextMenuEntry::new(format!("cut-row-{action}:{name}"), label).with_shortcut(shortcut);
        vec![
            menu("rename", "Rename", "F2"),
            menu("duplicate", "Duplicate", if cfg!(target_os = "macos") { "Cmd+D" } else { "Ctrl+D" }),
            menu("delete", "Delete", "Delete").with_danger(true),
        ]
    }

    pub(in crate::engine) fn act_on_cut_row(&mut self, id: &str) -> bool {
        let Some((action, name)) = id.strip_prefix("cut-row-").and_then(|id| id.split_once(':')) else { return false };
        self.act_on_named_cut(action, name)
    }

    fn act_on_named_cut(&mut self, action: &str, name: &str) -> bool {
        let Some(state) = self.cut_list_mut() else { return true };
        let Some(row) = state.saved.iter().position(|(saved, _)| saved == name) else { return true };
        state.list_focused = true;
        match action {
            "rename" | "delete" => {
                if state.selected_row() != Some(row) {
                    state.select(row);
                }
                if action == "rename" {
                    state.reveal(row);
                    self.begin_edit(super::super::super::Edit::CutName(row), cut_label(name, row));
                } else {
                    self.apply_region(Edit::Remove);
                }
            }
            "duplicate" => {
                let base = format!("{} Copy", cut_label(name, row));
                let result = self.copy_cut(name, &base);
                self.result(result);
            }
            _ => return false,
        }
        true
    }

    fn copy_cut(&mut self, name: &str, base: &str) -> Result<(), String> {
        let index = self.break_now().ok_or("This cut is no longer open.")?;
        let document = self.document.as_mut().ok_or("The scene isn't open.")?;
        let at = document.entities[index].components.iter().position(|part| part.kind == CUT && part.name == name)
            .ok_or("This cut is no longer available.")?;
        let copy = std::iter::once(base.to_owned()).chain((2usize..).map(|number| format!("{base} {number}")))
            .find(|name| !document.part_name_taken(index, name)).expect("a scene uses only finitely many cut names");
        document.copy_component(index, at, &copy)?;
        if let Some(state) = self.cut_list_mut() {
            state.selected = Some(copy);
        }
        self.follow_break(0.0);
        Ok(())
    }

    pub(in crate::engine) fn type_cut_name(&mut self, name: &str) -> Result<(), String> {
        let index = self.break_now().ok_or("This cut is no longer open.")?;
        let state = self.view3d.get_mut().as_mut().and_then(|view| view.breaking.as_mut())
            .map(|open| &mut open.region).filter(|state| state.active && !state.writing)
            .ok_or("This cut is no longer open.")?;
        let selected = state.selected.as_deref().ok_or("Select a cut first.")?;
        let document = self.document.as_mut().ok_or("The scene isn't open.")?;
        let at = document.entities[index].components.iter().position(|part| part.kind == CUT && part.name == selected)
            .ok_or("This cut is no longer available.")?;
        document.rename_component(index, at, name)?;
        let name = name.trim();
        if let Some((previous, _)) = state.saved.iter_mut().find(|(known, _)| known == selected) {
            name.clone_into(previous);
        }
        state.selected = Some(name.to_owned());
        Ok(())
    }

    pub(in crate::engine) fn type_cut_number(&mut self, which: u8, value: &str) -> Result<(), &'static str> {
        if self.view3d.get_mut().as_ref().is_some_and(|view| view.ruining.is_some()) {
            return self.type_ruin_number(which, value);
        }
        let state = self.view3d.get_mut().as_mut().and_then(|view| view.breaking.as_mut())
            .map(|open| &mut open.region).filter(|state| state.active && !state.writing)
            .ok_or("This cut is no longer open.")?;
        state.set_number(which, value)
    }

    pub(in crate::engine) fn begin_region(&mut self) {
        self.end_ruin(true);
        self.end_growth(true);
        self.end_array(true);
        self.end_scatter(true);
        self.end_break(true);
        let (Some(index), Some(document), Some(view)) = (self.selected(), &self.document, self.view3d.get_mut()) else {
            return;
        };
        if self.running || !breaking_allowed(document, index) {
            return;
        }
        view.keep_scene_tool(super::super::SceneTool::Cut);
        let of = pipeline::path(document, index);
        let open = view.breaking.get_or_insert_with(|| Breaking::new(of.clone(), Breakable3D::default()));
        if open.of != of {
            *open = Breaking::new(of, Breakable3D::default());
        }
        open.stop();
        open.picks = None;
        open.region.active = true;
        if !open.region.placed && document.entities[index].component(CUT).is_none() {
            open.region.picking = true;
        }
    }

    pub(super) fn press_region(&mut self, part: Part) -> bool {
        if !self.cut_saving() && self.press_unused_cut_files(part) {
            return true;
        }
        let Some(open) = self.view3d.get_mut().as_mut().and_then(|view| view.breaking.as_mut()) else {
            return false;
        };
        let state = &mut open.region;
        if state.active && state.writing {
            return true;
        }
        if state.active && part == Part::Pick(AREA, 0) {
            state.active = false;
            state.picking = false;
            self.begin_break();
            return true;
        }
        if part == Part::Pick(AREA, 1) {
            self.begin_region();
            return true;
        }
        if !state.active {
            return false;
        }
        match part {
            Part::Pick(SHAPE, at) => {
                state.draft.shape = SHAPES[usize::from(at).min(SHAPES.len() - 1)];
                if state.draft.shape == RegionShape::Stroke {
                    state.placed = !state.draft.points.is_empty();
                } else {
                    state.draft.points.clear();
                }
                if !state.placed {
                    state.picking = true;
                }
            }
            Part::Pick(REMOVED, at) => state.draft.removed = if at == 0 { CutRemoved3D::Vanish } else { CutRemoved3D::Rubble },
            Part::Press(PLACE) => {
                state.picking = !state.picking;
                state.triangles.clear();
            }
            Part::Press(INTERIOR) => self.offer(super::Offers::Interiors),
            Part::Press(SEED) => state.draft.seed = state.draft.seed.wrapping_add(1),
            Part::Press(ADVANCED) => state.advanced = !state.advanced,
            Part::Press(MASONRY) => {
                state.draft.masonry = if state.draft.masonry.min_element() > 0.0 {
                    Vec3::ZERO
                } else {
                    Vec3::new(0.20, 0.08, 0.20)
                };
            }
            Part::Number(which) => {
                if let Some(value) = state.number(which) {
                    self.begin_edit(super::super::super::Edit::ToolNumber(which), value);
                }
            }
            Part::Row(SAVED_FIRST, index) => {
                state.list_focused = true;
                state.select(index);
            }
            Part::Press(NEW) => {
                state.fresh();
                state.picking = true;
            }
            Part::Press(REMOVE_CUT) if state.selected.is_some() => self.apply_region(Edit::Remove),
            Part::Press(ADD) if state.placed => self.apply_region(Edit::Draft),
            Part::Press(APPLY_ALL) => self.apply_region(Edit::ApplyAll),
            _ => {}
        }
        true
    }

    pub(in crate::engine::viewport3d) fn begin_region_size(&mut self, point: Vec2, area: Rect) -> bool {
        let index = self.break_now();
        let Some(view) = self.view3d.get_mut() else { return false };
        let Some(place) = index.and_then(|index| view.scene.id_of(index)).and_then(|id| view.scene.world.world_matrix(id)) else { return false };
        let Some(open) = &mut view.breaking else { return false };
        let state = &mut open.region;
        let sight = view.stage.sight(area);
        let Some(handle) = state.size_knobs(place.into(), &sight).into_iter().rev().find(|handle| handle.at.distance(point) <= 9.0) else { return false };
        state.sizing = Some(Sizing { handle, from: point, before: state.draft.size });
        view.take_hold(Hold::ResizeCut, point);
        true
    }

    pub(in crate::engine::viewport3d) fn drag_region_size(&mut self, point: Vec2) {
        let Some(state) = self.view3d.get_mut().as_mut().and_then(|view| view.breaking.as_mut()).map(|open| &mut open.region) else { return };
        let Some(sizing) = &state.sizing else { return };
        let knob = &sizing.handle;
        let size = (sizing.before[knob.axis] + (point - sizing.from).dot(knob.direction) * knob.metres).clamp(SIZE.0, SIZE.1);
        if state.draft.shape == RegionShape::Sphere {
            state.draft.size = Vec3::splat(size);
        } else {
            state.draft.size[knob.axis] = size;
        }
    }

    pub(in crate::engine::viewport3d) fn end_region_size(&mut self, keep: bool) {
        if let Some(state) = self.view3d.get_mut().as_mut().and_then(|view| view.breaking.as_mut()).map(|open| &mut open.region)
            && let Some(sizing) = state.sizing.take() && !keep
        {
            state.draft.size = sizing.before;
        }
    }

    pub(in crate::engine::viewport3d) fn picking_region(&self) -> bool {
        self.view3d
            .borrow()
            .as_ref()
            .and_then(|view| view.breaking.as_ref())
            .is_some_and(|open| open.region.wants_placement())
    }

    pub(in crate::engine::viewport3d) fn pick_region(&mut self, point: Vec2, area: Rect) -> bool {
        let index = self.break_now();
        let Some(view) = self.view3d.get_mut() else { return false };
        let Some(region) = view
            .breaking
            .as_ref()
            .map(|open| &open.region)
            .filter(|region| region.wants_placement())
        else {
            return false;
        };
        let Some(id) = index.and_then(|index| view.scene.id_of(index)) else {
            return true;
        };
        let Some(place) = view.scene.world.world_matrix(id).filter(|place| place.matrix3.determinant().abs() > 1e-8) else {
            return true;
        };
        let mesh = region.mesh.clone().or_else(|| {
            view.scene.world.get::<Mesh3D>(id).and_then(|mesh| view.library.models.borrow().mesh(mesh.asset.as_str()))
        });
        let triangles = (mesh.is_none() && region.triangles.is_empty()).then(|| view.triangles(id, Vec3::ZERO));
        let Some(open) = &mut view.breaking else { return true };
        let state = &mut open.region;
        state.mesh = mesh;
        if let Some(triangles) = triangles {
            state.triangles = triangles;
        }
        let (from, along) = view.stage.ray(point, area);
        let local = place.inverse();
        let local_from = local.transform_point3(from);
        let local_along = local.transform_vector3(along);
        let away = if let Some(mesh) = &state.mesh {
            mesh.indices.iter().filter_map(|face| {
                let triangle = face.map(|point| Vec3::from(mesh.positions[point as usize]));
                meets(local_from, local_along, &triangle)
            }).min_by(f32::total_cmp)
        } else {
            state.triangles.iter().filter_map(|triangle| meets(from, along, triangle)).min_by(f32::total_cmp)
        };
        let Some(away) = away else { return false };
        let at = local_from + local_along * away;
        if state.draft.shape == RegionShape::Stroke {
            if !state.stroke_started {
                state.draft.points.clear();
                state.stroke_started = true;
            }
            if state
                .draft
                .points
                .last()
                .is_none_or(|last| place.transform_vector3(at - *last).length() > state.draft.size.x * 0.2)
            {
                state.draft.points.push(at);
            }
        } else {
            state.draft.center = at;
        }
        state.placed = true;
        state.error = None;
        true
    }

    pub(in crate::engine::viewport3d) fn begin_region_drag(&mut self) {
        if let Some(open) = self.view3d.get_mut().as_mut().and_then(|view| view.breaking.as_mut()) {
            open.region.stroke_started = false;
        }
    }

    pub(in crate::engine::viewport3d) fn end_region_drag(&mut self) {
        if let Some(open) = self.view3d.get_mut().as_mut().and_then(|view| view.breaking.as_mut()) {
            open.region.picking = false;
            open.region.mesh = None;
        }
    }

    fn apply_region(&mut self, edit: Edit) {
        let newer = self.document.as_ref().zip(self.view3d.get_mut().as_ref())
            .is_some_and(|(document, view)| view.breaking.as_ref().is_some_and(|open| open.seen != document.revision()));
        if newer {
            self.follow_break(0.0);
        }
        let index = self.break_now();
        let (Some(index), Some(view)) = (index, self.view3d.get_mut()) else {
            return;
        };
        let Some(open) = &mut view.breaking else { return };
        let of = open.of.clone();
        let state = &mut open.region;
        let (draft, selected) = (state.draft.clone(), state.selected.clone());
        state.error = None;
        state.note = None;
        state.picking = false;
        let started = self.start_scene_change(SceneChange::Cut(of), move |root, document, cancel| {
            let part = selected.and_then(|name| {
                document.entities[index]
                    .components
                    .iter()
                    .position(|part| part.name == name && part.kind == CUT)
            });
            let bake = match edit {
                Edit::Remove => cutting::remove(document, index, part.ok_or("The selected cut is gone.")?)?,
                Edit::Draft => {
                    let fields = cutting::fields(&draft);
                    if let Some(part) = part {
                        for (key, value) in fields {
                            document.preview_field(index, Some(part), key, value)?;
                        }
                    } else {
                        let fields: Vec<_> = fields.iter().map(|(key, value)| (*key, value.as_str())).collect();
                        cutting::add(document, index, &fields)?;
                    }
                    cutting::has_enabled_shape(document, index)
                }
                Edit::ApplyAll => cutting::has_enabled_shape(document, index),
            };
            if !bake {
                cutting::restore(document, index)?;
                return Ok(SceneFiles::default());
            }
            let goes_on = || !cancel.is_stopped();
            let mut scene = DocumentWorld3D::new(root);
            scene.read(document);
            let ground = OnceCell::new();
            let height = |document: &Document, x, y, z| {
                ground.get_or_init(|| Measurer::new(Library3D::new(root), document, &goes_on)).cut_height(index, x, y, z)
            };
            let applied = cutting::apply(root, &scene, document, index, height, &goes_on)?;
            let note = applied.masonry_note.clone().or_else(|| Some(applied.note.clone()));
            Ok(SceneFiles {
                note,
                keep: Some(Box::new(move || applied.keep())),
                ..SceneFiles::default()
            })
        });
        if let Some(open) = self.view3d.get_mut().as_mut().and_then(|view| view.breaking.as_mut()) {
            open.region.writing = started;
        }
    }

    pub(in crate::engine) fn cancel_region(&mut self) -> bool {
        if self.stop_cut() {
            return true;
        }
        let Some(state) = self.view3d.get_mut().as_mut()
            .and_then(|view| view.breaking.as_mut()).map(|open| &mut open.region)
        else { return false };
        if !state.active || !state.placed && !state.picking {
            return false;
        }
        state.fresh();
        true
    }
}

impl super::Viewport3D {
    pub(in crate::engine) fn cut_write_finished(&mut self, of: &[String], result: &Result<(), String>, note: Option<&str>) {
        if let Some(open) = self.breaking.as_mut().filter(|open| open.of.as_slice() == of) {
            open.region.writing = false;
            match result {
                Ok(()) => {
                    open.region.fresh();
                    open.region.note = note.filter(|note| note.contains("Follow Bricks")).map(str::to_owned);
                }
                Err(why) => open.region.error = Some(why.clone()),
            }
        }
    }

    pub(in crate::engine) fn cut_write_discarded(&mut self, of: &[String]) {
        if let Some(open) = self.breaking.as_mut().filter(|open| open.of.as_slice() == of) {
            open.region.writing = false;
        }
    }
}

fn breaking_allowed(document: &Document, index: usize) -> bool {
    document.is_3d() && !document.entities[index].locked(&document.source) && super::breaking::has_solid(document, index)
}

#[cfg(test)]
pub(super) fn test_cut(open: &mut Breaking) {
    open.region.draft = Cut3D {
        shape: RegionShape::Box,
        center: Vec3::new(1.25, 0.85, 0.0),
        size: Vec3::splat(0.65),
        jaggedness: 0.0,
        ..Default::default()
    };
    open.region.placed = true;
}

#[cfg(test)]
pub(super) fn test_imported_cut(open: &mut Breaking) {
    test_cut(open);
    open.region.draft.center = Vec3::new(0.85, 0.85, 0.5);
    open.region.draft.removed = CutRemoved3D::Vanish;
}

#[cfg(test)]
pub(in crate::engine::viewport3d) const ADD_FOR_TEST: u8 = ADD;
#[cfg(test)]
pub(in crate::engine::viewport3d) const REMOVE_CUT_FOR_TEST: u8 = REMOVE_CUT;
#[cfg(test)]
pub(in crate::engine::viewport3d) const SAVED_FIRST_FOR_TEST: u8 = SAVED_FIRST;

#[cfg(test)]
pub(super) fn test_stroke(open: &mut Breaking) {
    open.region.draft.shape = RegionShape::Stroke;
    open.region.picking = true;
}

#[cfg(test)]
pub(super) fn points(open: &Breaking) -> &[Vec3] {
    &open.region.draft.points
}

#[cfg(test)]
pub(super) fn is_pending(open: &Breaking) -> bool {
    open.region.writing
}

#[cfg(test)]
pub(super) fn selected_seed(open: &Breaking) -> u32 {
    assert!(open.region.selected.is_some());
    open.region.draft.seed
}

#[cfg(test)]
pub(super) fn bake_state(open: &Breaking) -> Option<BakeState> {
    open.region.bake
}


#[cfg(test)]
mod panel_tests {
    use horizon_input::{InputEvent, Key, Scroll};
    use horizon_ui::Widget;

    use crate::engine::script_saved_tests::Shown;
    use crate::engine::viewport3d::Chip;
    use crate::engine::Hit;

    use super::*;

    #[test]
    fn renaming_a_cut_keeps_the_draft_and_cannot_take_a_child_name() {
        let source = r#"scene 3d
entity Wall {
    PrototypeBlock3D wall { size: (3, 2, 0.3) },
    Cut3D "Cut 1" { size: (0.5, 0.5, 0.5) },
    entity "Cut 2" {},
}
"#;
        let mut shown = Shown::new(source);
        shown.look();
        shown.view_mut().begin_region();
        let until = Instant::now() + std::time::Duration::from_secs(5);
        loop {
            shown.look();
            let ready = shown.view().view3d.borrow().as_ref()
                .and_then(|view| view.breaking.as_ref())
                .is_some_and(|open| bake_state(open) == Some(BakeState::Missing));
            if ready {
                break;
            }
            assert!(Instant::now() < until, "cut bake state never settled");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        shown.view_mut().press_region(Part::Row(SAVED_FIRST, 0));
        shown.view_mut().type_cut_number(SIZE_X, "1.2").unwrap();
        assert!(shown.view_mut().type_cut_name("Cut 2").is_err());
        assert_eq!(shown.view().document.as_ref().unwrap().source, source);
        shown.view_mut().type_cut_name("Wall corner").unwrap();
        shown.look();
        let view = shown.view();
        let viewport = view.view3d.borrow();
        let region = &viewport.as_ref().unwrap().breaking.as_ref().unwrap().region;
        assert_eq!(region.selected.as_deref(), Some("Wall corner"));
        assert_eq!(region.draft.size.x, 1.2);

        let document = view.document.as_ref().unwrap();
        assert!(document.source.contains(r#"Cut3D "Wall corner""#));
        let declared = hidl_compiler::gameplay::Declared::default();
        let types = std::collections::BTreeMap::new();
        let surrounds = hidl_compiler::world::Surroundings {
            declared: &declared, types: &types, entity: &|_| None, missing: &|_| None, names: None,
        };
        let read = hidl_syntax::parse(&document.source, hidl_syntax::ParseOptions::default());
        assert!(read.errors.is_empty(), "{:?}", read.errors);
        let faults = hidl_compiler::world::check_document(&read.ast, &surrounds);
        assert!(faults.is_empty(), "{faults:?}");
    }

    #[test]
    fn adding_a_cut_skips_the_name_of_a_child_entity() {
        let source = r#"scene 3d
entity Wall {
    PrototypeBlock3D wall {},
    entity "Cut 1" {},
}
"#;
        let mut document = Document::parse("Wall.scene.hor".into(), source.into()).unwrap();
        cutting::add(&mut document, 0, &[]).unwrap();
        assert!(document.source.contains(r#"Cut3D "Cut 2""#));
    }

    #[test]
    fn four_cuts_keep_the_selected_actions_inside_the_viewport() {
        let source = "\
scene 3d
entity Wall {
    PrototypeBlock3D wall { size: (3, 2, 0.3) },
    Cut3D first { removed: rubble },
    Cut3D second {},
    Cut3D third {},
    Cut3D fourth {},
}
";
        let mut shown = Shown::new(source);
        shown.look();
        shown.view_mut().begin_region();
        let until = Instant::now() + std::time::Duration::from_secs(5);
        loop {
            shown.look();
            let ready = shown.view().view3d.borrow().as_ref()
                .and_then(|view| view.breaking.as_ref())
                .is_some_and(|open| bake_state(open) == Some(BakeState::Missing));
            if ready {
                break;
            }
            assert!(Instant::now() < until, "cut bake state never settled");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let row = |at| move |hit: &Hit| *hit == Hit::View3D(Chip::Tool(Part::Row(SAVED_FIRST, at)));
        let first = shown.area(row(0)).center();
        shown.click(first);
        for _ in 0..3 {
            shown.send(InputEvent::key(Key::Down, true));
            shown.send(InputEvent::key(Key::Down, false));
        }
        let fourth = shown.area(row(3)).center();
        shown.view_mut().type_cut_number(SIZE_X, "1.2").unwrap();
        shown.send(InputEvent::moved(fourth));
        shown.send(InputEvent::Scroll(Scroll::lines(Vec2::Y)));
        shown.area(row(0));
        let selected = |shown: &Shown| {
            shown.view().view3d.borrow().as_ref().unwrap().breaking.as_ref().unwrap().region.selected.clone()
        };
        assert_eq!(selected(&shown).as_deref(), Some("fourth"));
        assert_eq!(shown.view().view3d.borrow().as_ref().unwrap().breaking.as_ref().unwrap().region.draft.size.x, 1.2);
        assert!(!shown.view().hits.borrow().iter().any(|region| row(3)(&region.hit)));
        shown.send(InputEvent::key(Key::F2, true));
        let view = shown.view();
        let edit = view.edit.as_ref().unwrap();
        assert!(matches!(edit.kind, super::super::super::super::Edit::CutName(3)));
        assert_eq!(view.edit_spot(edit, &view.hits.borrow()), Some(shown.area(row(3))));
        shown.send(InputEvent::key(Key::Escape, true));
        shown.send(InputEvent::key(Key::Up, true));
        assert_eq!(selected(&shown).as_deref(), Some("third"));
        shown.send(InputEvent::key(Key::Down, true));
        shown.area(row(3));
        assert_eq!(selected(&shown).as_deref(), Some("fourth"));
        shown.view_mut().press_region(Part::Press(ADVANCED));
        shown.frame();

        let view = shown.view();
        let viewport = view.layout(Shown::BOUNDS).view;
        let hits = view.hits.borrow();
        let mut main = 0;
        for region in hits.iter() {
            if let Hit::View3D(Chip::Tool(part)) = region.hit {
                assert!(region.area.x >= viewport.x && region.area.y >= viewport.y);
                assert!(region.area.right() <= viewport.right() && region.area.bottom() <= viewport.bottom());
                main += usize::from(part == Part::Press(ADD) || part == Part::Press(NEW));
            }
        }
        assert_eq!(main, 2);
    }

    #[test]
    fn each_cut_menu_names_its_row_and_copies_authored_fields() {
        let source = r#"scene 3d
entity Wall {
    PrototypeBlock3D wall {},
    Cut3D first {},
    Cut3D second { enabled: false, seed: 19 },
    Cut3D third {},
    Cut3D fourth {},
    entity "second Copy" {},
}
"#;
        let mut shown = Shown::new(source);
        shown.look();
        shown.view_mut().begin_region();
        let until = Instant::now() + std::time::Duration::from_secs(5);
        loop {
            shown.look();
            let ready = shown.view().view3d.borrow().as_ref()
                .and_then(|view| view.breaking.as_ref())
                .is_some_and(|open| bake_state(open) == Some(BakeState::Missing));
            if ready {
                break;
            }
            assert!(Instant::now() < until, "cut bake state never settled");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let more = shown.area(|hit| *hit == Hit::View3D(Chip::Tool(Part::RowMenu(SAVED_FIRST, 1))));
        let view = shown.view();
        let menu = Widget::context_menu_at(view, Shown::BOUNDS, more.center());
        assert_eq!(menu.iter().map(|entry| entry.label.as_str()).collect::<Vec<_>>(), ["Rename", "Duplicate", "Delete"]);
        assert!(shown.view_mut().act_on_cut_row(&menu[0].id));
        assert!(matches!(shown.view().edit.as_ref().map(|edit| &edit.kind), Some(super::super::super::super::Edit::CutName(1))));
        shown.send(InputEvent::key(Key::Escape, true));
        let primary = if cfg!(target_os = "macos") { Key::SuperLeft } else { Key::ControlLeft };
        shown.send(InputEvent::key(primary, true));
        shown.send(InputEvent::key(Key::D, true));
        shown.send(InputEvent::key(Key::D, false));
        shown.send(InputEvent::key(primary, false));
        shown.look();
        let view = shown.view();
        let scene = view.document.as_ref().unwrap();
        assert!(scene.source.contains(r#"Cut3D "second Copy 2" { enabled: false, seed: 19 }"#));
        let viewport = view.view3d.borrow();
        let state = &viewport.as_ref().unwrap().breaking.as_ref().unwrap().region;
        assert_eq!(state.selected.as_deref(), Some("second Copy 2"));
        assert!((state.first..state.first + SAVED_ROWS).contains(&state.selected_row().unwrap()));
    }

    fn wait_for_cut(shown: &mut Shown) {
        let started = Instant::now();
        while shown.view().cut_saving() {
            assert!(started.elapsed() < std::time::Duration::from_secs(30), "cut apply timed out");
            std::thread::sleep(std::time::Duration::from_millis(20));
            shown.frame();
        }
    }

    #[test]
    fn follow_bricks_switch_limits_scene_fields_and_stroke_hiding() {
        let folder = tempfile::tempdir().unwrap();
        let source = "\
scene 3d

entity Wall {
    position: (0, 1, 0),
    PrototypeBlock3D wall { size: (3, 2, 0.3) },
}
";
        let mut shown = Shown::new(source);
        shown.view_mut().project = Some(folder.path().to_path_buf());
        shown.look();
        shown.view_mut().choose(vec![0]);
        shown.frame();
        shown.view_mut().begin_region();
        shown.frame();

        {
            let mut view = shown.view().view3d.borrow_mut();
            let open = view.as_mut().unwrap().breaking.as_mut().unwrap();
            test_cut(open);
            open.region.draft.removed = CutRemoved3D::Rubble;
        }
        shown.view_mut().press_region(Part::Press(ADVANCED));
        shown.frame();

        // Initially Follow Bricks is off and Chunks is shown.
        let has_line = |shown: &Shown, pred: fn(&Line) -> bool| {
            shown
                .view()
                .view3d
                .borrow()
                .as_ref()
                .unwrap()
                .breaking
                .as_ref()
                .unwrap()
                .region
                .lines()
                .iter()
                .any(pred)
        };
        assert!(has_line(&shown, |line| matches!(line, Line::Number(CHUNKS, ..))));
        assert!(has_line(&shown, |line| matches!(line, Line::Switch(MASONRY, "Follow Bricks", false, _))));

        // Turn Follow Bricks on: Chunks hides and brick dimensions appear.
        shown.view_mut().press_region(Part::Press(MASONRY));
        shown.frame();
        assert!(!has_line(&shown, |line| matches!(line, Line::Number(CHUNKS, ..))));
        assert!(has_line(&shown, |line| matches!(line, Line::Switch(MASONRY, "Follow Bricks", true, _))));
        assert!(has_line(&shown, |line| matches!(line, Line::Number(MASONRY_X, ..))));
        assert!(has_line(&shown, |line| matches!(line, Line::Number(MASONRY_Y, ..))));
        assert!(has_line(&shown, |line| matches!(line, Line::Number(MASONRY_Z, ..))));

        // Test exact engine limits: 0.025 m and 0.6 m are accepted and applied without fallback.
        shown.view_mut().type_cut_number(MASONRY_X, "0.6").unwrap();
        shown.view_mut().type_cut_number(MASONRY_Y, "0.025").unwrap();
        shown.view_mut().type_cut_number(MASONRY_Z, "0.24").unwrap();
        {
            let view = shown.view().view3d.borrow();
            let draft = &view.as_ref().unwrap().breaking.as_ref().unwrap().region.draft;
            assert_eq!(draft.masonry, Vec3::new(MASONRY_MAX, MASONRY_MIN, 0.24));
        }

        // Apply Box cut: masonry fields are written to scene and no fallback note appears.
        shown.view_mut().press_region(Part::Press(ADD));
        wait_for_cut(&mut shown);

        let after = shown.view().document.as_ref().unwrap().source.clone();
        assert!(after.contains("masonry: (0.6, 0.025, 0.24)"), "{after}");
        let note = shown.view().view3d.borrow().as_ref().unwrap().breaking.as_ref().unwrap().region.note.clone();
        assert_eq!(note, None, "exact 0.025 and 0.6 limits must not trigger masonry fallback");

        // Switching to Stroke hides Follow Bricks and the three brick fields.
        shown.view_mut().press_region(Part::Press(NEW));
        shown.view_mut().press_region(Part::Press(MASONRY));
        shown.view_mut().press_region(Part::Pick(SHAPE, 2));
        shown.frame();
        assert!(!has_line(&shown, |line| matches!(line, Line::Switch(MASONRY, ..))));
        assert!(!has_line(&shown, |line| matches!(line, Line::Number(MASONRY_X, ..))));
    }

    #[test]
    fn remove_cut_footer_button_undoes_in_one_step() {
        let folder = tempfile::tempdir().unwrap();
        let source = "\
scene 3d

entity Wall {
    position: (0, 1, 0),
    PrototypeBlock3D wall { size: (3, 2, 0.3) },
}
";
        let mut shown = Shown::new(source);
        shown.view_mut().project = Some(folder.path().to_path_buf());
        shown.look();
        shown.view_mut().choose(vec![0]);
        shown.frame();
        shown.view_mut().begin_region();
        shown.frame();
        {
            let mut view = shown.view().view3d.borrow_mut();
            test_cut(view.as_mut().unwrap().breaking.as_mut().unwrap());
        }
        shown.view_mut().press_region(Part::Press(ADD));
        wait_for_cut(&mut shown);
        let baked = shown.view().document.as_ref().unwrap().source.clone();
        assert!(baked.contains("Cut3D") && baked.contains("ruins/"), "{baked}");

        // Select the cut and click Remove Cut in the footer.
        shown.view_mut().press_region(Part::Row(SAVED_FIRST, 0));
        shown.frame();
        shown.view_mut().press_region(Part::Press(REMOVE_CUT));
        wait_for_cut(&mut shown);
        let restored = shown.view().document.as_ref().unwrap().source.clone();
        assert!(!restored.contains("Cut3D"), "{restored}");
        assert!(!restored.contains("ruins/"), "{restored}");

        // One Undo step brings back both the Cut3D and the baked mesh.
        shown.view_mut().document.as_mut().unwrap().undo();
        shown.frame();
        assert_eq!(shown.view().document.as_ref().unwrap().source, baked);
    }

    #[test]
    fn tilted_follow_bricks_surfaces_fallback_note_in_cut_panel() {
        let folder = tempfile::tempdir().unwrap();
        let source = "\
scene 3d

entity Wall {
    position: (0, 1, 0),
    rotation: (25, 0, 0),
    PrototypeBlock3D wall { size: (3, 2, 0.3) },
}
";
        let mut shown = Shown::new(source);
        shown.view_mut().project = Some(folder.path().to_path_buf());
        shown.look();
        shown.view_mut().choose(vec![0]);
        shown.frame();
        shown.view_mut().begin_region();
        shown.frame();
        {
            let mut view = shown.view().view3d.borrow_mut();
            let open = view.as_mut().unwrap().breaking.as_mut().unwrap();
            test_cut(open);
            open.region.draft.masonry = Vec3::new(0.24, 0.08, 0.24);
        }
        shown.view_mut().press_region(Part::Press(ADD));
        wait_for_cut(&mut shown);

        let view = shown.view().view3d.borrow();
        let region = &view.as_ref().unwrap().breaking.as_ref().unwrap().region;
        let note = region.note.as_deref().expect("tilted Follow Bricks cut must show fallback note");
        assert!(note.contains("Follow Bricks"), "{note}");
        assert!(region.lines().iter().any(|line| matches!(line, Line::Note(text) if text.contains("Follow Bricks"))));
    }
}
