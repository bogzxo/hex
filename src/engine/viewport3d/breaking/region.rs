//! Regional cuts share the Break panel with the whole-model tool.

use std::sync::mpsc::{Receiver, TryRecvError, channel};

use glam::{Affine3A, Vec2, Vec3};
use horizon::assets3d::AssetPath;
use horizon::blockout3d::pieces::RegionShape;
use horizon::components3d::{Breakable3D, Cut3D, CutRemoved3D};
use horizon_agent::Cancel;
use horizon_core::Rect;
use horizon_ui::Theme;
use horizon_ui::overlay::{Form, Shape};

use super::super::super::cutting::{self, CUT};
use super::super::super::document::Document;
use super::super::super::library3d::Library3D;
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
const MAX_SUPPORT_WIDTH: f32 = 1.0;
const SIZE: (f32, f32) = (0.05, 30.0);
const SHAPES: [RegionShape; 3] = [RegionShape::Sphere, RegionShape::Box, RegionShape::Stroke];
const SHAPE_NAMES: [&str; 3] = ["Sphere", "Box", "Stroke"];
const AREAS: [&str; 2] = ["Whole Model", "Region"];
const BEHAVIOR: [&str; 2] = ["Vanish", "Rubble"];

struct Pending {
    revision: u64,
    cancel: Cancel,
    done: Receiver<Result<(String, Option<cutting::Applied>), String>>,
}

impl Drop for Pending {
    fn drop(&mut self) {
        self.cancel.stop();
    }
}

#[derive(Default)]
pub(super) struct Regions {
    pub(super) active: bool,
    draft: Cut3D,
    placed: bool,
    picking: bool,
    triangles: Vec<[Vec3; 3]>,
    saved: Vec<(String, Cut3D)>,
    selected: Option<String>,
    page: usize,
    pending: Option<Pending>,
    error: Option<String>,
}

pub(super) fn area(region: bool) -> Line {
    Line::Pick(AREA, &AREAS, usize::from(region), "Area of the break")
}

impl Regions {
    pub(super) fn read(&mut self, document: &Document, index: usize, scene: &DocumentWorld3D) {
        self.triangles.clear();
        let components = scene.components_of(document, index);
        self.saved = document.entities[index]
            .components
            .iter()
            .zip(components)
            .filter_map(|(part, id)| Some((part.name.clone(), scene.world.component::<Cut3D>(id?)?.clone())))
            .collect();
        self.page = self.page.min(self.saved.len().saturating_sub(1) / SAVED_ROWS);
        if self
            .selected
            .as_ref()
            .is_some_and(|name| !self.saved.iter().any(|(known, _)| name == known))
        {
            self.fresh();
        }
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
        let mut lines = vec![Line::Title("Break"), Line::Pick(super::TAB, &super::TABS, 0, "Step"), area(true)];
        if let Some(why) = &self.error {
            lines.push(Line::Note(why.clone()));
        }
        if self.pending.is_some() {
            lines.push(Line::Said(STATUS, "Applying cuts…".to_owned(), ""));
            return lines;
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
            (cut.support_width / MAX_SUPPORT_WIDTH).clamp(0.0, 1.0),
            "Connections narrower than this near the cut break away",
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
        lines.push(Line::Said(SEED, format!("Seed  {}", cut.seed), "Choose a new fracture seed"));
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
            buttons.push((REMOVE, "Remove".to_owned(), "Remove this region and apply the remaining cuts"));
            buttons.push((NEW, "New".to_owned(), "Start another region"));
        }
        if self.placed {
            let label = if self.selected.is_some() { "Apply" } else { "Add Cut" };
            buttons.push((ADD, label.to_owned(), "Bake the regions into a model"));
        }
        if !buttons.is_empty() {
            lines.push(Line::Buttons(buttons));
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
            SUPPORT_WIDTH => cut.support_width = (share.clamp(0.0, 1.0) * MAX_SUPPORT_WIDTH * 100.0).round() / 100.0,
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
    }

    pub(super) fn press_region(&mut self, part: Part) -> bool {
        let Some(open) = self.view3d.get_mut().as_mut().and_then(|view| view.breaking.as_mut()) else {
            return false;
        };
        let state = &mut open.region;
        if state.pending.is_some() {
            return true;
        }
        let whole_tab = match part {
            Part::Pick(super::TAB, tab @ 1..=2) => Some(tab),
            _ => None,
        };
        if state.active && (part == Part::Pick(AREA, 0) || whole_tab.is_some()) {
            state.active = false;
            state.picking = false;
            self.begin_break();
            if let Some(tab) = whole_tab {
                self.press_break(Part::Pick(super::TAB, tab));
            }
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
            Part::Press(NEW) => state.fresh(),
            Part::Press(ADD) if state.placed => self.apply_region(false),
            Part::Press(REMOVE) if state.selected.is_some() => self.apply_region(true),
            _ => {}
        }
        true
    }

    pub(in crate::engine::viewport3d) fn picking_region(&self) -> bool {
        self.view3d
            .borrow()
            .as_ref()
            .and_then(|view| view.breaking.as_ref())
            .is_some_and(|open| open.region.active && open.region.picking)
    }

    pub(in crate::engine::viewport3d) fn pick_region(&mut self, point: Vec2, area: Rect) -> bool {
        let index = self.break_now();
        let Some(view) = self.view3d.get_mut() else { return false };
        let Some(region) = view
            .breaking
            .as_ref()
            .map(|open| &open.region)
            .filter(|region| region.active && region.picking)
        else {
            return false;
        };
        let Some(id) = index.and_then(|index| view.scene.id_of(index)) else {
            return true;
        };
        let Some(place) = view.scene.world.world_matrix(id).filter(|place| place.matrix3.determinant().abs() > 1e-8) else {
            return true;
        };
        let triangles = region.triangles.is_empty().then(|| view.triangles(id, Vec3::ZERO));
        let Some(open) = &mut view.breaking else { return true };
        let state = &mut open.region;
        if let Some(triangles) = triangles {
            state.triangles = triangles;
        }
        let (from, along) = view.stage.ray(point, area);
        let Some(away) = state
            .triangles
            .iter()
            .filter_map(|triangle| meets(from, along, triangle))
            .min_by(f32::total_cmp)
        else {
            return true;
        };
        let at = place.inverse().transform_point3(from + along * away);
        if state.draft.shape == RegionShape::Stroke {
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
            if open.region.draft.shape == RegionShape::Stroke {
                open.region.draft.points.clear();
                open.region.placed = false;
            }
        }
    }

    pub(in crate::engine::viewport3d) fn end_region_drag(&mut self) {
        if let Some(open) = self.view3d.get_mut().as_mut().and_then(|view| view.breaking.as_mut()) {
            open.region.picking = false;
            open.region.triangles.clear();
        }
    }

    fn apply_region(&mut self, remove: bool) {
        let index = self.break_now();
        let (Some(index), Some(document), Some(view)) = (index, &self.document, self.view3d.get_mut()) else {
            return;
        };
        let Some(open) = &mut view.breaking else { return };
        let state = &mut open.region;
        let (path, text, revision) = (document.path.clone(), document.source.clone(), document.revision());
        let (root, draft, selected) = (view.library.root.clone(), state.draft.clone(), state.selected.clone());
        let (tell, done) = channel();
        let cancel = Cancel::default();
        let stop = cancel.clone();
        let work = move || {
            let apply = || {
                let mut document = Document::parse(path, text)?;
                let part = selected.and_then(|name| {
                    document.entities[index]
                        .components
                        .iter()
                        .position(|part| part.name == name && part.kind == CUT)
                });
                let bake = if remove {
                    cutting::remove(&mut document, index, part.ok_or("The selected region is gone.")?)?
                } else {
                    let fields = cutting::fields(&draft);
                    if let Some(part) = part {
                        for (key, value) in fields {
                            document.preview_field(index, Some(part), key, value)?;
                        }
                    } else {
                        let fields: Vec<_> = fields.iter().map(|(key, value)| (*key, value.as_str())).collect();
                        cutting::add(&mut document, index, &fields)?;
                    }
                    true
                };
                let applied = if bake {
                    let goes_on = || !stop.is_stopped();
                    let mut measurer = Measurer::new(Library3D::new(&root), &document, &goes_on);
                    Some(measurer.apply_cuts(&mut document, index, &goes_on)?)
                } else {
                    None
                };
                Ok((document.source, applied))
            };
            _ = tell.send(apply());
        };
        state.error = None;
        state.picking = false;
        match std::thread::Builder::new().name("hex-cut-region".into()).spawn(work) {
            Ok(_) => state.pending = Some(Pending { revision, cancel, done }),
            Err(why) => state.error = Some(format!("Can't start the cut: {why}")),
        }
    }

    pub(super) fn follow_region(&mut self) -> Option<f32> {
        let state = &mut self.view3d.get_mut().as_mut()?.breaking.as_mut()?.region;
        let pending = state.pending.as_ref()?;
        let answer = match pending.done.try_recv() {
            Ok(answer) => answer,
            Err(TryRecvError::Empty) => return Some(LOADING),
            Err(TryRecvError::Disconnected) => Err("The cut ended before it was applied.".to_owned()),
        };
        let revision = pending.revision;
        state.pending = None;
        let Some(document) = self.document.as_mut() else { return None };
        let applied = answer.and_then(|(text, file)| {
            if document.revision() != revision {
                return Err("The scene changed while the cut was being applied. Try again.".to_owned());
            }
            document.change_text(text)?;
            Ok(file.map(|file| {
                let note = file.note.clone();
                file.keep();
                note
            }))
        });
        match applied {
            Ok(note) => {
                state.fresh();
                self.result(Ok(()));
                if let Some(note) = note {
                    self.push_console(note, false);
                }
            }
            Err(why) => state.error = Some(why),
        }
        Some(0.0)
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
pub(super) fn is_pending(open: &Breaking) -> bool {
    open.region.pending.is_some()
}
