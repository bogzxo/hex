//! Regional cuts share the Break panel with the whole-model tool.

use std::cell::OnceCell;
use std::path::Path;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::Instant;

use glam::{Affine3A, Vec2, Vec3};
use horizon::assets3d::{AssetPath, BakeState, cut_state};
use horizon::blockout3d::pieces::RegionShape;
use horizon::components3d::{Breakable3D, Cut3D, CutRemoved3D, Mesh3D, cuts_of};
use horizon::render3d::nanite::CollisionMesh;
use horizon::scene::EntityId;
use horizon_core::Rect;
use horizon_ui::Theme;
use horizon_ui::overlay::{Form, Shape};

use super::super::super::cutting::{self, CUT};
use super::super::super::document::Document;
use super::super::super::library3d::Library3D;
use super::super::super::scene_change::{SceneChange, SceneFiles};
use super::super::super::world3d::DocumentWorld3D;
use super::super::ground::meets;
use super::super::measure::Measurer;
use super::{Breaking, COUNT, EngineWorkspaceView, INTERIOR, LOADING, Line, NOTHING, Part, THICK, grown, number, pipeline, share_of, stem_of};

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
pub(super) const REMOVE: u8 = 92;
const NEW: u8 = 93;
const PREVIOUS: u8 = 94;
const NEXT: u8 = 95;
const STATUS: u8 = 96;
pub(super) const SAVED_FIRST: u8 = 97;
const SAVED_ROWS: usize = 3;
const SUPPORT_WIDTH: u8 = 100;
pub(super) const APPLY_ALL: u8 = 101;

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

#[derive(Default)]
pub(super) struct Regions {
    pub(super) active: bool,
    draft: Cut3D,
    placed: bool,
    picking: bool,
    stroke_started: bool,
    mesh: Option<Arc<CollisionMesh>>,
    triangles: Vec<[Vec3; 3]>,
    saved: Vec<(String, Cut3D)>,
    selected: Option<String>,
    page: usize,
    pub(super) writing: bool,
    error: Option<String>,
    bake: Option<BakeState>,
    not_applied: bool,
    checking: Option<Receiver<BakeState>>,
    changed: Option<Instant>,
    pub(super) unused: super::unused::Files,
}

pub(super) fn area(region: bool) -> Line {
    Line::Pick(AREA, &AREAS, usize::from(region), "Area of the break")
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
        self.page = self.page.min(self.saved.len().saturating_sub(1) / SAVED_ROWS);
        if let Some(name) = &self.selected {
            match self.saved.iter().find(|(known, _)| name == known) {
                Some((_, cut)) if previous.as_ref() != Some(cut) => {
                    self.draft = cut.clone();
                    self.placed = true;
                    self.picking = false;
                }
                Some(_) => {}
                None => self.fresh(),
            }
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
        let (tell, answer) = channel();
        let root = root.to_owned();
        let baked = cut.baked.clone();
        let work = move || { _ = tell.send(cut_state(&root, &recipe, &baked)); };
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

    pub(super) fn placement_hint(&self) -> Option<&'static str> {
        if !self.wants_placement() {
            return None;
        }
        Some(if self.draft.shape == RegionShape::Stroke {
            "Drag across the model to mark the cut."
        } else {
            "Drag the region onto a corner, an edge or a wall. Everything outside stays as it is."
        })
    }

    fn fresh(&mut self) {
        self.selected = None;
        self.placed = false;
        self.picking = false;
        self.draft.points.clear();
        self.error = None;
    }

    fn select(&mut self, index: usize) {
        if let Some((name, cut)) = self.saved.get(index) {
            self.selected = Some(name.clone());
            self.draft = cut.clone();
            self.placed = true;
            self.picking = false;
            self.error = None;
        }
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
        lines.push(Line::Pick(SHAPE, &SHAPE_NAMES, shape, "Region shape"));
        let placing = if cut.shape == RegionShape::Stroke {
            "Draw Stroke"
        } else {
            "Place Region"
        };
        let explains = if cut.shape == RegionShape::Stroke {
            "Drag across the model to mark the cut"
        } else {
            "Drag onto a corner, edge or wall"
        };
        lines.push(Line::Switch(PLACE, placing, self.picking, explains));
        let size = |id, name, value| {
            Line::Slide(
                id,
                format!("{name}  {} m", number(value)),
                share_of(SIZE, value),
                "Size of the removed region",
            )
        };
        match cut.shape {
            RegionShape::Sphere => lines.push(size(SIZE_X, "Diameter", cut.size.x)),
            RegionShape::Stroke => lines.push(size(SIZE_X, "Width", cut.size.x)),
            RegionShape::Box => lines.extend([
                size(SIZE_X, "Width", cut.size.x),
                size(SIZE_Y, "Height", cut.size.y),
                size(SIZE_Z, "Depth", cut.size.z),
            ]),
        }
        lines.push(Line::Slide(
            JAGGED,
            format!("Jaggedness  {:.0}%", cut.jaggedness * 100.0),
            cut.jaggedness,
            "Roughness of the fracture surface",
        ));
        let interior = if cut.interior.is_empty() {
            NOTHING
        } else {
            stem_of(cut.interior.as_str())
        };
        lines.push(Line::Menu(INTERIOR, "Interior", interior.to_owned(), "Texture of the fracture surface"));
        lines.push(Line::Slide(
            THICKNESS,
            format!("Thickness  {} m", number(cut.thickness)),
            share_of(THICK, cut.thickness),
            "Thickness of flat surfaces where they break",
        ));
        lines.push(Line::Slide(
            SUPPORT_WIDTH,
            format!("Support  {} m", number(cut.support_width)),
            (cut.support_width / MOST_SUPPORT).clamp(0.0, 1.0),
            "Narrow supports break away. Wider supports can fail under load.",
        ));
        let rubble = cut.removed == CutRemoved3D::Rubble;
        lines.push(Line::Pick(REMOVED, &BEHAVIOR, usize::from(rubble), "What becomes of the removed part"));
        if rubble {
            lines.push(Line::Slide(
                CHUNKS,
                format!("Chunks  {}", cut.chunks),
                share_of(COUNT, cut.chunks as f32),
                "Approximate number of rubble pieces",
            ));
        }
        lines.push(Line::Buttons(vec![(SEED, format!("New Seed  ({})", cut.seed), "Choose a new fracture seed")]));
        for (row, (name, cut)) in self.saved.iter().skip(self.page * SAVED_ROWS).take(SAVED_ROWS).enumerate() {
            let mark = if self.selected.as_ref() == Some(name) { "●" } else { "○" };
            let result = if cut.removed == CutRemoved3D::Rubble {
                format!("{} chunks", cut.chunks)
            } else {
                "vanish".to_owned()
            };
            lines.push(Line::Said(
                SAVED_FIRST + row as u8,
                format!("{mark}  {name}  ·  {result}"),
                "Edit this cut",
            ));
        }
        if self.saved.len() > SAVED_ROWS {
            lines.push(Line::Buttons(vec![
                (PREVIOUS, "Previous".to_owned(), "Show the previous cuts"),
                (NEXT, "Next".to_owned(), "Show the next cuts"),
            ]));
        }
        let mut buttons = Vec::new();
        if self.selected.is_some() {
            buttons.push((REMOVE, "Remove Cut".to_owned(), "Remove this cut and apply the others"));
            buttons.push((NEW, "New".to_owned(), "Start another region"));
        }
        if self.placed {
            let label = if self.selected.is_some() { "Apply" } else { "Add Cut" };
            buttons.push((ADD, label.to_owned(), "Bake the cuts into a model"));
        }
        if !buttons.is_empty() {
            lines.push(Line::Buttons(buttons));
        }
        match self.bake {
            Some(BakeState::UpToDate) => lines.push(Line::Said(STATUS, "Up to date".into(), "")),
            Some(BakeState::Outdated) => lines.push(Line::Note("Outdated. The model or the cuts have changed.".into())),
            Some(BakeState::Missing) if self.not_applied => lines.push(Line::Note("Not applied yet.".into())),
            Some(BakeState::Missing) => lines.push(Line::Note("The file is missing or can't be read.".into())),
            None => {}
        }
        if matches!(self.bake, Some(BakeState::Outdated | BakeState::Missing)) {
            lines.push(Line::Buttons(vec![(APPLY_ALL, "Apply Cuts".to_owned(), "Bake all enabled cuts")]));
        }
        self.unused.lines(&mut lines);
        if self.writing {
            lines.push(Line::Said(STATUS, "Applying cuts… Press Esc to stop.".to_owned(), ""));
        }
        lines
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
            CHUNKS => cut.chunks = grown(COUNT, share).round() as u32,
            _ => {}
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
            .flat_map(|(_, cut)| draw(cut).into_iter().map(|form| Shape::new(form).lined(1.0, theme.warning())))
            .collect();
        if self.placed {
            shapes.extend(draw(&self.draft).into_iter().map(|form| Shape::new(form).lined(2.0, theme.accent)));
        }
        shapes
    }
}

impl EngineWorkspaceView {
    pub(in crate::engine) fn begin_region(&mut self) {
        self.end_array(true);
        self.end_scatter(true);
        self.end_break(true);
        let (Some(index), Some(document), Some(view)) = (self.selected(), &self.document, self.view3d.get_mut()) else {
            return;
        };
        if self.running || !breaking_allowed(document, index) {
            return;
        }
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
            Part::Press(PREVIOUS) => state.page = state.page.saturating_sub(1),
            Part::Press(NEXT) => state.page = (state.page + 1).min(state.saved.len().saturating_sub(1) / SAVED_ROWS),
            Part::Press(row) if (SAVED_FIRST..SAVED_FIRST + SAVED_ROWS as u8).contains(&row) => {
                state.select(state.page * SAVED_ROWS + usize::from(row - SAVED_FIRST))
            }
            Part::Press(NEW) => {
                state.fresh();
                state.picking = true;
            }
            Part::Press(ADD) if state.placed => self.apply_region(Edit::Draft),
            Part::Press(REMOVE) if state.selected.is_some() => self.apply_region(Edit::Remove),
            Part::Press(APPLY_ALL) => self.apply_region(Edit::ApplyAll),
            _ => {}
        }
        true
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
                    cutting::has_enabled_cut(document, index)
                }
                Edit::ApplyAll => cutting::has_enabled_cut(document, index),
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
            Ok(SceneFiles {
                note: Some(applied.note.clone()),
                keep: Some(Box::new(move || applied.keep())),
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
    pub(in crate::engine) fn cut_write_finished(&mut self, of: &[String], result: &Result<(), String>) {
        if let Some(open) = self.breaking.as_mut().filter(|open| open.of.as_slice() == of) {
            open.region.writing = false;
            match result {
                Ok(()) => open.region.fresh(),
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
