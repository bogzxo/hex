//! Draws and edits outlines, inside walls, openings and roofs.

use std::collections::HashMap;
use std::rc::Rc;

use glam::{Affine3, Vec2, Vec3, Vec3Swizzles};
use horizon::build3d::{FloorPlan, Opening, Room};
use horizon::components3d;
use horizon_core::Rect;
use horizon_ui::{
    Theme,
    look::parts,
    overlay::{Form, Plate, PlateCorner, SceneLabel, Shape},
};

use super::super::document::Document;
use super::super::floor_plan::{self, PLAN, component};
use super::super::{EngineWorkspaceView, pipeline};
use super::ground::{enters, meets};
use super::tool_panel::{Line, Part, Tracks, share_of};
use super::{Hold, OverScene, Viewport3D, plane_meets};

const TAB: u8 = 80;
pub(super) const MODE: u8 = 81;
const HEIGHT: u8 = 82;
const THICKNESS: u8 = 83;
const FLOORS: u8 = 84;
const ROOF: u8 = 85;
const PITCH: u8 = 86;
const OVERHANG: u8 = 87;
const FINISH: u8 = 88;
const CANCEL: u8 = 89;
const DOOR: u8 = 90;
const WINDOW: u8 = 91;
const DELETE: u8 = 92;
const COLLISION: u8 = 93;
const FLOOR: u8 = 94;
const EDIT_SHAPE: u8 = 96;
const ROOF_THICKNESS: u8 = 97;
const ROOFS: &[&str] = &["None", "Flat", "Gable", "Hip"];
const FIELDS: &[(u8, &str, &str, f32, f32)] = &[
    (HEIGHT, "height", "Height", 1.5, 8.0),
    (THICKNESS, "thickness", "Thickness", 0.05, 1.5),
    (FLOORS, "floors", "Floors", 1.0, 12.0),
    (PITCH, "roof_pitch", "Roof Pitch", 5.0, 75.0),
    (OVERHANG, "roof_overhang", "Overhang", 0.0, 2.5),
    (ROOF_THICKNESS, "roof_thickness", "Roof Thickness", 0.01, 0.6),
];

#[derive(Default)]
struct Draft {
    outline: Vec<Vec2>,
    inner_start: Option<Vec2>,
}

struct Drag {
    revision: u64,
    from: Vec2,
    plan: FloorPlan,
    wall: u32,
    elevation: f32,
    distance: f32,
    typed: String,
    next: Option<FloorPlan>,
    fault: Option<String>,
}

pub(in super::super) struct PlanPanel {
    of: Vec<String>,
    seen: u64,
    pub plan: FloorPlan,
    tab: usize,
    mode: usize,
    wall: Option<u32>,
    floor: u32,
    draft: Draft,
    drag: Option<Drag>,
    before: Option<String>,
    rooms: Vec<Room>,
    room_items: Rc<[(String, f32)]>,
    faults: Vec<String>,
    collision: bool,
    pub tracks: Tracks,
}

impl PlanPanel {
    pub(super) fn stop_drawing(&mut self) {
        if self.mode != 1 {
            self.mode = 1;
            self.draft = Draft::default();
        }
    }

    pub fn corner_height(&self) -> Option<f32> {
        (self.tab == 0 && self.mode == 1).then(|| self.edge_height())
    }

    fn edge_height(&self) -> f32 {
        self.plan.height * (self.floor + 1) as f32
    }

    fn shown_plan(&self) -> &FloorPlan {
        self.drag.as_ref().and_then(|drag| drag.next.as_ref()).unwrap_or(&self.plan)
    }

    pub fn lines(&self) -> Vec<Line> {
        let mut lines = vec![
            Line::Title("Floor Plan"),
            Line::Pick(
                TAB,
                &["Plan", "Openings", "Roof"],
                self.tab,
                "Floor plan tools",
            ),
        ];
        match self.tab {
            0 => {
                lines.push(Line::Pick(
                    MODE,
                    &["Draw", "Edit", "Inner Wall"],
                    self.mode,
                    "What a click does in the plan",
                ));
                if self.mode == 0 {
                    lines.push(Line::Buttons(vec![
                        (CANCEL, "Cancel".into(), "Discard the draft"),
                        (
                            FINISH,
                            "Close Outline".into(),
                            "Use the points in the new outline",
                        ),
                    ]));
                    return lines;
                }
                self.slider(&mut lines, HEIGHT, self.plan.height);
                self.slider(&mut lines, THICKNESS, self.plan.thickness);
                self.slider(&mut lines, FLOORS, self.plan.floors as f32);
                if let Some([a, b]) = self.wall.and_then(|wall| self.shown_plan().wall(wall)) {
                    lines.push(Line::Readout("Selected Wall".into(), format!("{:.2} m", a.distance(b))));
                    lines.push(Line::Actions(vec![(DELETE, "Delete Wall".into(), "Remove the wall and flag its openings")], None));
                }
                if let Some(fault) = self.drag.as_ref().and_then(|drag| drag.fault.as_ref()) {
                    lines.push(Line::Note(fault.clone()));
                }
                lines.push(Line::Actions(
                    vec![(EDIT_SHAPE, "Edit Shape".into(), "Turn this floor plan into an editable solid")],
                    None,
                ));
                lines.push(Line::Switch(
                    COLLISION,
                    "Collision",
                    self.collision,
                    "Things can bump into the building",
                ));
                for room in self
                    .rooms
                    .iter()
                    .filter(|room| room.floor == self.floor)
                    .take(4)
                {
                    lines.push(Line::Readout(room.name.clone(), format!("{:.1} m²", room.area)));
                }
            }
            1 => {
                if self.plan.floors > 1 {
                    lines.push(Line::Slide(
                        FLOOR,
                        format!("Floor  {}", self.floor + 1),
                        share_of((0.0, (self.plan.floors - 1) as f32), self.floor as f32),
                        "Floor for new openings",
                    ));
                }
                if self.wall.is_some() {
                    lines.push(Line::Buttons(vec![
                        (DOOR, "Add Door".into(), "Cut a door in the selected wall"),
                        (
                            WINDOW,
                            "Add Window".into(),
                            "Cut a window in the selected wall",
                        ),
                    ]));
                } else {
                    lines.push(Line::Note("Select a wall for the opening.".into()));
                }
                for fault in self.faults.iter().take(3) {
                    lines.push(Line::Note(fault.clone()));
                }
            }
            _ => {
                use horizon::build3d::RoofStyle;
                let roof = match self.plan.roof.style {
                    RoofStyle::None => 0,
                    RoofStyle::Flat => 1,
                    RoofStyle::Gable => 2,
                    RoofStyle::Hip => 3,
                };
                lines.push(Line::Pick(ROOF, ROOFS, roof, "Roof shape"));
                if roof != 0 {
                    self.slider(&mut lines, OVERHANG, self.plan.roof.overhang);
                    self.slider(&mut lines, ROOF_THICKNESS, self.plan.roof.thickness);
                }
                if roof >= 2 {
                    self.slider(&mut lines, PITCH, self.plan.roof.pitch);
                    if floor_plan::walls(&self.plan.outline)
                        .next()
                        .is_some_and(|[a, b]| {
                            let x = (b - a).normalize_or_zero();
                            floor_plan::walls(&self.plan.outline).any(|[a, b]| {
                                let leg = (b - a).normalize_or_zero();
                                x.dot(leg).abs() > 0.001 && x.perp_dot(leg).abs() > 0.001
                            })
                        })
                    {
                        lines.push(Line::Note("The outline needs right angles for a pitched roof. It will use a flat roof.".into()));
                    }
                }
            }
        }
        lines
    }

    fn slider(&self, lines: &mut Vec<Line>, key: u8, value: f32) {
        let Some(&(_, _, label, low, high)) = FIELDS.iter().find(|entry| entry.0 == key) else {
            return;
        };
        let units = match key {
            PITCH => "°",
            FLOORS => "",
            _ => " m",
        };
        let said = if key == FLOORS {
            format!("{label}  {value:.0}")
        } else {
            format!("{label}  {value:.2}{units}")
        };
        lines.push(Line::Slide(key, said, share_of((low, high), value), label));
    }
}

fn blank_plan() -> FloorPlan {
    FloorPlan {
        outline: Vec::new(),
        inner_walls: Vec::new(),
        height: 3.0,
        thickness: 0.25,
        floors: 1,
        openings: Vec::new(),
        stairwells: Vec::new(),
        roof: Default::default(),
    }
}

impl EngineWorkspaceView {
    pub(in crate::engine) fn rooms_for_inspector(&self) -> Option<Rc<[(String, f32)]>> {
        let doc = self.document.as_ref()?;
        let index = self.selected()?;
        let held = self.view3d.borrow();
        let plan = held.as_ref()?.plan.as_ref()?;
        (plan.seen == doc.revision() && plan.of == pipeline::path(doc, index) && !plan.room_items.is_empty())
            .then(|| Rc::clone(&plan.room_items))
    }

    pub(in super::super) fn follow_plan(&mut self) {
        let selected = self
            .selected()
            .filter(|_| !self.running && self.chosen().len() == 1);
        let (Some(document), Some(view)) = (&self.document, self.view3d.get_mut()) else {
            return;
        };
        let Some(index) = selected.filter(|&index| {
            document.entities.get(index).is_some_and(|entity| {
                entity.component(PLAN).is_some_and(|plan| {
                super::super::document::field_value(&plan.fields, &document.source, &["enabled"]) != Some("false")
            }) && !entity.locked(&document.source)
            })
        }) else {
            view.plan = None;
            return;
        };
        let of = pipeline::path(document, index);
        let seen = document.revision();
        if view
            .plan
            .as_ref()
            .is_some_and(|panel| panel.of == of && panel.seen == seen)
        {
            return;
        }
        if !view.scene.is_up_to_date(document) {
            view.scene.read(document);
        }
        let id = view.scene.id_of(index);
        let world = &view.scene.world;
        let plan = id
            .and_then(|id| components3d::floor_plan(world, id))
            .unwrap_or_else(blank_plan);
        let rooms = plan.rooms().unwrap_or_default();
        let room_items = rooms.iter().map(|room| {
            let name = if plan.floors > 1 { format!("Floor {}  {}", room.floor + 1, room.name) } else { room.name.clone() };
            (name, room.area)
        }).collect::<Rc<[_]>>();
        let faults = id.map_or_else(Vec::new, |id| {
            let plan_fault = components3d::invalid_plan(world, id)
                .into_iter()
                .map(|fault| format!("{fault}."));
            plan_fault
                .chain(components3d::invalid_openings(world, id).into_iter().map(
                    |(child, fault)| {
                        let name = world.entity(child).map_or("Opening", |entity| entity.name.as_str());
                        format!("{name}, {fault}.")
                    },
                ))
                .collect()
        });
        let collision = id
            .and_then(|id| world.get::<components3d::FloorPlan3D>(id))
            .is_some_and(|plan| plan.collision);
        if let Some(panel) = &mut view.plan
            && panel.of == of
        {
            panel.plan = plan;
            panel.seen = seen;
            panel.rooms = rooms;
            panel.room_items = room_items;
            panel.faults = faults;
            panel.collision = collision;
            panel.floor = panel.floor.min(panel.plan.floors.saturating_sub(1));
            return;
        }
        let mode = usize::from(!plan.outline.is_empty());
        if mode == 0 {
            view.keep_scene_tool(super::SceneTool::Plan);
        }
        view.plan = Some(PlanPanel {
            of,
            seen,
            plan,
            tab: 0,
            mode,
            wall: None,
            floor: 0,
            draft: Draft::default(),
            drag: None,
            before: None,
            rooms,
            room_items,
            faults,
            collision,
            tracks: Vec::new(),
        });
    }

    pub(super) fn press_plan(&mut self, part: Part) {
        if part == Part::Press(EDIT_SHAPE) {
            return self.edit_shape();
        }
        let index = self.selected();
        let (Some(index), Some(document), Some(view)) =
            (index, &mut self.document, self.view3d.get_mut())
        else {
            return;
        };
        if matches!(part, Part::Pick(MODE, 0 | 2)) && view.plan.is_some() {
            view.keep_scene_tool(super::SceneTool::Plan);
        }
        let Some(panel) = &mut view.plan else { return };
        let write = |document: &mut Document, field: &str, value: String| {
            let component = component(document, index, PLAN).ok_or("Can't find the floor plan")?;
            document.write_field(index, Some(component), field, value)
        };
        let result = match part {
            Part::Pick(TAB, tab) => {
                panel.tab = usize::from(tab);
                Ok(())
            }
            Part::Pick(MODE, mode) => {
                panel.mode = usize::from(mode);
                panel.draft = Draft::default();
                Ok(())
            }
            Part::Pick(ROOF, shape) => {
                write(document, "roof", ROOFS[usize::from(shape)].to_lowercase())
            }
            Part::Press(COLLISION) => write(document, "collision", (!panel.collision).to_string()),
            Part::Press(CANCEL) => {
                panel.draft = Draft::default();
                panel.mode = 1;
                Ok(())
            }
            Part::Press(FINISH) => {
                let mut next = panel.plan.clone();
                next.outline.clone_from(&panel.draft.outline);
                next.inner_walls.clear();
                let ready = next.rooms().map_err(|why| why.to_string());
                ready.and_then(|_| {
                    let result = floor_plan::replace_plan(
                        document,
                        index,
                        &panel.plan,
                        &next,
                        |_, along| (floor_plan::MISSING_WALL, along),
                    );
                    if result.is_ok() {
                        panel.mode = 1;
                        panel.draft = Draft::default();
                    }
                    result
                })
            }
            Part::Press(DELETE) => remove_wall(document, index, panel),
            Part::Press(DOOR) | Part::Press(WINDOW) => {
                add_opening(document, index, panel, part == Part::Press(DOOR))
            }
            _ => Ok(()),
        };
        self.result(result);
    }

    pub(super) fn slide_plan(&mut self, which: u8, x: f32) {
        let Some(index) = self.selected() else { return };
        let (Some(document), Some(view)) = (&mut self.document, self.view3d.get_mut()) else {
            return;
        };
        let Some(panel) = &mut view.plan else { return };
        let Some((_, track)) = panel.tracks.iter().find(|(id, _)| *id == which) else {
            return;
        };
        let share = parts::share_at(*track, x);
        if which == FLOOR {
            panel.floor = (share * panel.plan.floors.saturating_sub(1) as f32).round() as u32;
            return;
        }
        let Some(&(_, key, _, low, high)) = FIELDS.iter().find(|field| field.0 == which) else {
            return;
        };
        let Some(part) = component(document, index, PLAN) else {
            return;
        };
        panel.before.get_or_insert_with(|| document.source.clone());
        let value = low + share * (high - low);
        let value = if which == FLOORS {
            format!("{value:.0}")
        } else {
            format!("{value:.2}")
        };
        let result = document.preview_field(index, Some(part), key, value);
        self.result(result);
    }

    pub(super) fn finish_plan_outline(&mut self) -> bool {
        let drawing = self
            .view3d
            .get_mut()
            .as_ref()
            .and_then(|view| view.plan.as_ref())
            .filter(|panel| panel.tab == 0 && panel.mode == 0)
            .map(|panel| panel.draft.outline.len());
        let Some(points) = drawing else {
            return false;
        };
        if points >= 3 {
            self.press_plan(Part::Press(FINISH));
        }
        true
    }

    pub(super) fn begin_plan(
        &mut self,
        point: Vec2,
        area: Rect,
        before_path_handles: bool,
    ) -> bool {
        let Some(index) = self.selected() else {
            return false;
        };
        let (Some(document), Some(view)) = (&mut self.document, self.view3d.get_mut()) else {
            return false;
        };
        let grid = view.grid;
        let sight = view.stage.sight(area);
        let place: Affine3 = document.world3(index).into();
        let Some(panel) = &mut view.plan else {
            return false;
        };
        let drawing = panel.tab == 0 && panel.mode != 1;
        if drawing != before_path_handles {
            return false;
        }
        let ray = sight.ray(point);
        if drawing {
            let Some(at) = local_point(place, ray, 0.0) else {
                return false;
            };
            let snap = |at: Vec2| grid.map_or(at, |step| (at / step).round() * step);
            let at = snap(at);
            if panel.mode == 0 {
                if panel.draft.outline.len() >= 3
                    && panel.draft.outline[0].distance(at) < grid.unwrap_or(0.15) * 0.6
                {
                    self.press_plan(Part::Press(FINISH));
                } else if panel
                    .draft
                    .outline
                    .last()
                    .is_none_or(|last| last.distance(at) > 0.01)
                {
                    panel.draft.outline.push(at);
                }
                return true;
            }
            let at = floor_plan::nearest(&panel.plan.outline, at, grid.unwrap_or(0.25) * 2.0)
                .unwrap_or(at);
            if let Some(start) = panel.draft.inner_start.take() {
                let mut next = panel.plan.clone();
                next.inner_walls.push([start, at]);
                let result = next
                    .rooms()
                    .map_err(|why| why.to_string())
                    .and_then(|_| floor_plan::write_plan(document, index, &next, true));
                self.result(result);
            } else {
                panel.draft.inner_start = Some(at);
            }
            return true;
        }
        let elevation = panel.edge_height();
        let walls: Vec<[Vec2; 2]> = floor_plan::walls(&panel.plan.outline)
            .chain(panel.plan.inner_walls.iter().copied())
            .collect();
        let edge_hits: Vec<_> = walls
            .iter()
            .enumerate()
            .filter_map(|(index, &[a, b])| {
                let wa = place.transform_point3(Vec3::new(a.x, elevation, a.y));
                let wb = place.transform_point3(Vec3::new(b.x, elevation, b.y));
                let sa = sight.on_screen(wa)?;
                let sb = sight.on_screen(wb)?;
                let t = ((point - sa).dot(sb - sa) / sa.distance_squared(sb).max(1e-5)).clamp(0.0, 1.0);
                let distance = point.distance(sa.lerp(sb, t));
                let depth = (wa.lerp(wb, t) - ray.0).dot(ray.1);
                (distance < 14.0 && depth > 0.0).then_some((index as u32, distance, depth))
            })
            .collect();
        let inv = place.inverse();
        let local_origin = inv.transform_point3(ray.0);
        let local_dir = inv.transform_vector3(ray.1);
        let total_height = panel.plan.floors as f32 * panel.plan.height;
        let face_hits: Vec<_> = walls
            .iter()
            .enumerate()
            .filter_map(|(index, &[a, b])| {
                let edge = b - a;
                let len_sq = edge.length_squared();
                if len_sq < 1e-6 {
                    return None;
                }
                let normal = Vec3::new(-edge.y, 0.0, edge.x);
                let denom = local_dir.dot(normal);
                if denom.abs() < 1e-6 {
                    return None;
                }
                let t = (Vec3::new(a.x, 0.0, a.y) - local_origin).dot(normal) / denom;
                if t <= 0.0 {
                    return None;
                }
                let hit = local_origin + local_dir * t;
                let u = (Vec2::new(hit.x, hit.z) - a).dot(edge) / len_sq;
                ((-0.01..=1.01).contains(&u) && (0.0..=total_height).contains(&hit.y)).then_some((index as u32, t))
            })
            .collect();
        let edge_winner = edge_hits
            .iter()
            .map(|&(_, distance, _)| distance)
            .reduce(f32::min)
            .map(|nearest| {
                edge_hits
                    .iter()
                    .copied()
                    .filter(|&(_, distance, _)| distance <= nearest + 0.25)
                    .min_by_key(|&(wall, _, _)| (panel.wall != Some(wall), wall))
                    .unwrap()
            });
        let face_winner = face_hits
            .iter()
            .map(|&(_, t)| t)
            .reduce(f32::min)
            .map(|nearest| {
                face_hits
                    .iter()
                    .copied()
                    .filter(|&(_, t)| t <= nearest + 0.05)
                    .min_by_key(|&(wall, _)| (panel.wall != Some(wall), wall))
                    .unwrap()
            });
        // A crate in front of the wall takes the click itself.
        let face_winner = face_winner.filter(|&(_, t)| !view.is_covered(index, ray, t));
        let Some(panel) = &mut view.plan else {
            return false;
        };
        let (wall, by_edge) = match (edge_winner, face_winner) {
            (Some((wall, _, edge_depth)), Some((_, face_depth))) if face_depth >= edge_depth - 0.15 => (wall, true),
            (Some((wall, _, _)), None) => (wall, true),
            (_, Some((wall, _))) => (wall, false),
            (None, None) => return false,
        };
        panel.wall = Some(wall);
        // At eye level one pixel on the face is a large step across the floor, so only the top edge moves the wall.
        if panel.tab == 0
            && by_edge
            && let Some(at) = local_point(place, ray, elevation)
        {
            panel.drag = Some(Drag {
                revision: document.revision(),
                from: at,
                plan: panel.plan.clone(),
                wall,
                elevation,
                distance: 0.0,
                typed: String::new(),
                next: None,
                fault: None,
            });
            view.take_hold(Hold::Plan, point);
        }
        true
    }

    pub(super) fn drag_plan(&mut self, point: Vec2, area: Rect, free: bool, typed: Option<char>) {
        let Some(index) = self.selected() else { return };
        let (Some(document), Some(view)) = (&self.document, self.view3d.get_mut()) else {
            return;
        };
        let Some(drag) = view.plan.as_mut().and_then(|plan| plan.drag.as_mut()) else {
            return;
        };
        if drag.revision != document.revision() {
            view.plan.as_mut().unwrap().drag = None;
            components3d::end_building_preview(&mut view.scene.world);
            return;
        }
        let Some([a, b]) = drag.plan.wall(drag.wall) else {
            return;
        };
        let Some(at) = local_point(document.world3(index).into(), view.stage.ray(point, area), drag.elevation)
        else {
            return;
        };
        if let Some(key) = typed {
            if key == '\u{8}' {
                drag.typed.pop();
            } else {
                drag.typed.push(key);
            }
        }
        let distance = (at - drag.from).dot((b - a).normalize_or_zero().perp());
        let grid = if free { None } else { view.grid };
        let metres = if drag.typed.is_empty() {
            grid.map_or(distance, |step| (distance / step).round() * step)
        } else if let Ok(value) = drag.typed.parse::<f32>() {
            value
        } else {
            return;
        };
        if !metres.is_finite() || (metres - drag.distance).abs() < 1e-5 {
            return;
        }
        drag.distance = metres;
        match floor_plan::move_wall(&drag.plan, drag.wall, metres) {
            Ok(next) => {
                drag.next = Some(next);
                drag.fault = None;
            }
            Err(why) => {
                drag.next = None;
                drag.fault = Some(why);
            }
        }
        if let Some((draft, id)) = drag.next.as_ref().zip(view.scene.id_of(index)) {
            components3d::preview_plan(&mut view.scene.world, id, draft.clone());
        } else {
            components3d::end_building_preview(&mut view.scene.world);
        }
    }

    pub(super) fn end_plan(&mut self, keep: bool) {
        let index = self.selected();
        let (Some(view), Some(document)) = (self.view3d.get_mut().as_mut(), &mut self.document) else { return };
        let Some(panel) = &mut view.plan else { return };
        if let Some(drag) = panel.drag.take() {
            components3d::end_building_preview(&mut view.scene.world);
            if keep && drag.revision == document.revision()
                && let Some((index, next)) = index.zip(drag.next)
            {
                let result = floor_plan::write_plan(document, index, &next, true);
                self.result(result);
            }
        } else if let Some(before) = panel.before.take() {
            if keep {
                document.finish_edit(before);
            } else {
                document.cancel_edit(before);
            }
        }
    }
}

fn add_opening(
    document: &mut Document,
    index: usize,
    panel: &PlanPanel,
    door: bool,
) -> Result<(), String> {
    let wall = panel.wall.ok_or("Select a wall first")?;
    let [a, b] = panel.plan.wall(wall).ok_or("Can't find this wall")?;
    let size = if door {
        Vec2::new(0.9, 2.1)
    } else {
        Vec2::new(1.2, 1.0)
    };
    let sill = if door { 0.0 } else { 0.9 };
    let floor = panel.floor.min(panel.plan.floors.saturating_sub(1));
    let opening = Opening {
        wall,
        along: a.distance(b) * 0.5,
        size,
        sill,
        floor,
    };
    panel
        .plan
        .place_opening(opening)
        .map_err(|why| why.to_string())?;
    floor_plan::create_opening(
        document,
        index,
        opening,
        if door { "Door" } else { "Window" },
        "",
    )
}

fn remove_wall(document: &mut Document, index: usize, panel: &mut PlanPanel) -> Result<(), String> {
    let wall = panel.wall.ok_or("Select a wall first")? as usize;
    let count = panel.plan.outline.len();
    let mut next = panel.plan.clone();
    let mut removed = None;
    if wall < count {
        if count < 4 {
            return Err("An outline needs at least three walls".into());
        }
        let corner = (wall + 1) % count;
        next.outline.remove(corner);
        removed = Some(corner);
    } else if wall - count < next.inner_walls.len() {
        next.inner_walls.remove(wall - count);
    } else {
        return Err("Can't find this wall".into());
    }
    next.rooms().map_err(|why| why.to_string())?;
    floor_plan::replace_plan(document, index, &panel.plan, &next, |old, along| {
        let old = old as usize;
        if old == wall || Some(old) == removed {
            (floor_plan::MISSING_WALL, along)
        } else {
            (
                (old - usize::from(old > removed.unwrap_or(wall))) as u32,
                along,
            )
        }
    })?;
    panel.wall = None;
    Ok(())
}

fn local_point(place: Affine3, ray: (Vec3, Vec3), elevation: f32) -> Option<Vec2> {
    let back = place.inverse();
    if !back.is_finite() {
        return None;
    }
    let ray = (back.transform_point3(ray.0), back.transform_vector3(ray.1));
    plane_meets(ray, Vec3::Y * elevation, Vec3::Y).map(|point| point.xz())
}

impl Viewport3D {
    /// Whether something other than this entity stands in the way of a ray before `most`.
    fn is_covered(&self, index: usize, (from, along): (Vec3, Vec3), most: f32) -> bool {
        let mut boxes = HashMap::new();
        self.solids()
            .into_iter()
            .filter(|id| self.scene.index_of(*id).is_some_and(|of| of != index))
            .filter(|id| self.quick_box(*id, &mut boxes).and_then(|span| enters(from, along, span)).is_some_and(|near| near < most))
            .any(|id| self.triangles(id, Vec3::ZERO).iter().any(|triangle| meets(from, along, triangle).is_some_and(|away| away < most)))
    }

    pub(super) fn plan_distance(&self) -> Option<String> {
        let drag = self.plan.as_ref()?.drag.as_ref()?;
        Some(if drag.typed.is_empty() {
            format!("{:+.2} m", drag.distance)
        } else {
            format!("{} m", drag.typed)
        })
    }

    pub(super) fn draw_plan(
        &self,
        over: &mut OverScene,
        document: &Document,
        index: usize,
        theme: &Theme,
    ) {
        let Some(panel) = &self.plan else {
            return;
        };
        let place: Affine3 = document.world3(index).into();
        let plan = panel.shown_plan();
        let top = panel.edge_height();
        let point = |at: Vec2, top| place.transform_point3(Vec3::new(at.x, top, at.y));
        let editing = panel.tab == 0 && panel.mode == 1;
        if editing && panel.drag.is_none() && self.bend.is_none() {
            over.plates.push(Plate::new(PlateCorner::BottomLeft)
                .line("Drag a corner or a wall. Doors and windows move with it.")
                .line("Type a number for an exact length."));
        }
        if panel.tab == 0 && panel.mode == 0 {
            for pair in panel.draft.outline.windows(2) {
                over.shapes.push(
                    Shape::new(Form::Line {
                        places: vec![point(pair[0], 0.0), point(pair[1], 0.0)],
                        is_closed: false,
                    })
                    .lined(2.0, theme.accent),
                );
            }
            for &at in &panel.draft.outline {
                over.shapes.push(
                    Shape::new(Form::Dot {
                        at: point(at, 0.0),
                        size: 5.0,
                    })
                    .filled(theme.accent),
                );
            }
            return;
        }
        for (i, [a, b]) in floor_plan::walls(&plan.outline)
            .chain(plan.inner_walls.iter().copied())
            .enumerate()
        {
            let selected = panel.wall == Some(i as u32);
            let ink = if selected {
                theme.accent
            } else {
                theme.muted
            };
            over.shapes.push(
                Shape::new(Form::Line {
                    places: vec![point(a, top), point(b, top)],
                    is_closed: false,
                })
                .lined(if selected { 2.5 } else { 1.0 }, ink),
            );
            if editing && (i < plan.outline.len() || selected) {
                over.labels.push(SceneLabel {
                    at: point(a.lerp(b, 0.5), top),
                    offset: Vec2::new(0.0, -14.0),
                    text: format!("{:.2} m", a.distance(b)),
                });
            }
        }
        if let Some(at) = panel.draft.inner_start {
            over.shapes.push(
                Shape::new(Form::Dot {
                    at: point(at, 0.0),
                    size: 5.0,
                })
                .filled(theme.accent),
            );
        }
    }
}


#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::script_saved_tests::Shown;
    use horizon::scene_view::ViewCamera;

    const HOUSE: &str = r#"scene 3d
entity House {
    Path3D outline { points: [(-4, 0, -3), (4, 0, -3), (4, 0, 3), (-4, 0, 3)], closed: true, corners: sharp },
    FloorPlan3D plan { height: 3, inner_walls: [(0, -3, 0, 3)] },
    entity Door { Opening3D door { wall: 0, along: 2 } },
}
"#;

    fn house() -> (tempfile::TempDir, Shown) {
        let root = tempfile::tempdir().unwrap();
        let mut shown = Shown::new(HOUSE);
        shown.view_mut().project = Some(root.path().to_path_buf());
        shown.look();
        shown.view_mut().choose(vec![0]);
        shown.frame();
        (root, shown)
    }

    #[test]
    fn floor_plan_measurements_follow_the_floor_and_the_wall_draft() {
        let (_root, mut shown) = house();
        let view = shown.view_mut();
        let document = view.document.as_ref().unwrap();
        let viewport = view.view3d.get_mut().as_mut().unwrap();
        let panel = viewport.plan.as_mut().unwrap();
        panel.plan.floors = 2;
        panel.floor = 1;
        panel.wall = Some(0);
        assert!(panel.lines().iter().any(|line| matches!(line, Line::Actions(actions, None) if actions.iter().any(|(action, _, _)| *action == EDIT_SHAPE))));
        assert_eq!(panel.corner_height(), Some(6.0));
        let mut over = OverScene::default();
        viewport.draw_plan(&mut over, document, 0, &Theme::default());
        assert_eq!(over.labels.len(), 4);
        assert!(over.labels.iter().all(|label| label.at.y == 6.0));
        assert!(over.labels.iter().any(|label| label.text == "8.00 m" && label.at.z == -3.0));

        let panel = viewport.plan.as_mut().unwrap();
        let mut next = panel.plan.clone();
        next.outline[1].x += 1.0;
        panel.drag = Some(Drag {
            revision: document.revision(), from: Vec2::ZERO, plan: panel.plan.clone(), wall: 0,
            elevation: 6.0, distance: 1.0, typed: String::new(), next: Some(next), fault: None,
        });
        over.clear();
        viewport.draw_plan(&mut over, document, 0, &Theme::default());
        assert!(over.labels.iter().any(|label| label.text == "9.00 m" && label.at.z == -3.0));
    }

    #[test]
    fn ruler_route_kit_and_plan_drawing_take_turns() {
        use super::super::Chip;
        let (_root, mut shown) = house();
        let view = shown.view_mut();
        view.press_3d(Chip::Ruler);
        assert!(view.view3d.get_mut().as_ref().unwrap().ruler.active);
        view.begin_kit();
        let stage = view.view3d.get_mut().as_ref().unwrap();
        assert!(stage.kit.is_some() && !stage.ruler.active);

        view.press_3d(Chip::Navigation);
        view.press_3d(Chip::NavigationPath);
        let stage = view.view3d.get_mut().as_ref().unwrap();
        assert!(stage.navigation.tests_path && stage.kit.is_none());

        view.press_plan(Part::Pick(MODE, 0));
        let stage = view.view3d.get_mut().as_ref().unwrap();
        assert!(stage.plan.as_ref().is_some_and(|plan| plan.mode == 0));
        assert!(!stage.navigation.tests_path);
        view.press_3d(Chip::Ruler);
        let stage = view.view3d.get_mut().as_ref().unwrap();
        assert!(stage.ruler.active);
        assert!(stage.plan.as_ref().is_some_and(|plan| plan.mode == 1));

        view.press_plan(Part::Pick(MODE, 2));
        let stage = view.view3d.get_mut().as_ref().unwrap();
        assert!(!stage.ruler.active);
        assert!(stage.plan.as_ref().is_some_and(|plan| plan.mode == 2));
        view.begin_kit();
        let stage = view.view3d.get_mut().as_ref().unwrap();
        assert!(stage.kit.is_some());
        assert!(stage.plan.as_ref().is_some_and(|plan| plan.mode == 1));

        let mut blank = Shown::new("scene 3d\nentity NewHouse { FloorPlan3D plan {} }\n");
        blank.look();
        let view = blank.view_mut();
        view.choose(vec![]);
        view.follow_plan();
        view.press_3d(Chip::Ruler);
        assert!(view.view3d.get_mut().as_ref().unwrap().ruler.active);
        view.choose(vec![0]);
        view.follow_plan();
        let stage = view.view3d.get_mut().as_ref().unwrap();
        assert!(!stage.ruler.active);
        assert!(stage.plan.as_ref().is_some_and(|plan| plan.mode == 0));
    }

    #[test]
    fn the_selected_wall_wins_an_almost_equal_hit_at_a_junction() {
        for turn in [0.0_f32, 37.0] {
            let root = tempfile::tempdir().unwrap();
            let text = HOUSE.replace("entity House {", &format!("entity House {{\n rotation: (0, {turn}, 0),"));
            let mut shown = Shown::new(&text);
            shown.view_mut().project = Some(root.path().to_path_buf());
            shown.look();
            let view = shown.view_mut();
            view.choose(vec![0]);
            view.follow_plan();
            let area = Rect::new(0.0, 0.0, 1280.0, 720.0);
            let camera = ViewCamera::towards(Vec3::new(-8.0, 11.0, -12.0), Vec3::ZERO);
            let sight = camera.sight(area);
            view.view3d.get_mut().as_mut().unwrap().stage.camera = camera;
            let place: Affine3 = view.document.as_ref().unwrap().world3(0).into();
            let at = |x, z| sight.on_screen(place.transform_point3(Vec3::new(x, 3.0, z))).unwrap();
            let joint = at(0.0, -3.0);
            let outside = (at(4.0, -3.0) - joint).normalize();
            let inside = (at(0.0, 3.0) - joint).normalize();
            let near = joint + 6.0 * (outside + inside).normalize();
            for (selected, wanted) in [(None, 0), (Some(0), 0), (Some(4), 4)] {
                for point in [joint, near] {
                    view.view3d.get_mut().as_mut().unwrap().plan.as_mut().unwrap().wall = selected;
                    assert!(view.begin_plan(point, area, false));
                    let plan = view.view3d.get_mut().as_ref().unwrap().plan.as_ref().unwrap();
                    assert_eq!(plan.wall, Some(wanted), "plan turned {turn} degrees, selected {selected:?}");
                    view.end_plan(false);
                }
            }
        }
    }

    #[test]
    fn dragging_a_plan_wall_moves_its_door_and_inner_wall_in_one_edit() {
        let (_root, mut shown) = house();
        let area = Rect::new(0.0, 0.0, 1280.0, 720.0);
        let camera = ViewCamera::towards(Vec3::new(-8.0, 11.0, -12.0), Vec3::ZERO);
        let sight = camera.sight(area);
        let from = sight.on_screen(Vec3::new(0.0, 3.0, -3.0)).unwrap();
        let to = sight.on_screen(Vec3::new(0.0, 3.0, -2.0)).unwrap();
        let view = shown.view_mut();
        view.view3d.get_mut().as_mut().unwrap().stage.camera = camera;
        assert!(view.begin_plan(from, area, false));
        view.drag_plan(to, area, true, None);
        assert_eq!(view.document.as_ref().unwrap().source, HOUSE);
        view.end_plan(false);
        assert_eq!(view.document.as_ref().unwrap().source, HOUSE);

        assert!(view.begin_plan(from, area, false));
        view.drag_plan(to, area, true, None);
        view.end_plan(true);
        view.follow_plan();
        let plan = &view.view3d.get_mut().as_ref().unwrap().plan.as_ref().unwrap().plan;
        assert!((plan.inner_walls[0][0] - Vec2::new(0.0, -2.0)).length() < 0.002);
        let door = plan.place_opening(plan.openings[0]).unwrap().position;
        assert!(door.distance(Vec3::new(-2.0, 0.0, -2.0)) < 0.002, "{door}");
        let document = view.document.as_mut().unwrap();
        document.undo();
        assert_eq!(document.source, HOUSE);
    }

    #[test]
    fn deleting_a_wall_keeps_its_opening_as_a_fault() {
        let (_root, mut shown) = house();
        let view = shown.view_mut();
        let viewport = view.view3d.get_mut().as_mut().unwrap();
        let panel = viewport.plan.as_mut().unwrap();
        panel.wall = Some(0);
        panel.plan.inner_walls.clear();
        view.press_plan(Part::Press(DELETE));
        view.follow_plan();
        let panel = view.view3d.get_mut().as_ref().unwrap().plan.as_ref().unwrap();
        assert_eq!(panel.plan.openings.len(), 1);
        assert_eq!(panel.faults.len(), 1);
        assert_eq!(panel.plan.outline.len(), 3);
        let doc = view.document.as_mut().unwrap();
        doc.undo();
        assert_eq!(doc.source, HOUSE);
    }


    #[test]
    fn dragging_a_wall_in_a_large_scene_takes_under_sixteen_milliseconds() {
        let root = tempfile::tempdir().unwrap();
        let mut text = HOUSE.to_owned();
        for number in 0..1000 {
            text.push_str(&format!("entity Marker{number} {{ position: ({number}, 0, 20) }}\n"));
        }
        let mut shown = Shown::new(&text);
        shown.view_mut().project = Some(root.path().to_path_buf());
        shown.look();
        let view = shown.view_mut();
        view.follow_plan();
        let area = Rect::new(0.0, 0.0, 1280.0, 720.0);
        let camera = ViewCamera::towards(Vec3::new(-8.0, 11.0, -12.0), Vec3::ZERO);
        let sight = camera.sight(area);
        let from = sight.on_screen(Vec3::new(0.0, 3.0, -3.0)).unwrap();
        view.view3d.get_mut().as_mut().unwrap().stage.camera = camera;
        assert!(view.begin_plan(from, area, false));
        let mut samples = [0.0; 7];
        for (n, sample) in samples.iter_mut().enumerate() {
            let to = sight.on_screen(Vec3::new(0.0, 3.0, -2.9 + n as f32 * 0.03)).unwrap();
            let began = std::time::Instant::now();
            view.drag_plan(to, area, true, None);
            let viewport = view.view3d.get_mut().as_mut().unwrap();
            assert!(viewport.plan.as_ref().unwrap().drag.as_ref().unwrap().next.is_some());
            components3d::show_buildings(&mut viewport.scene.world);
            *sample = began.elapsed().as_secs_f64() * 1000.0;
        }
        samples.sort_by(f64::total_cmp);
        eprintln!("Moving a wall in a scene with 1000 other entities took {:.2} ms (median)", samples[3]);
        assert!(samples[3] < 16.0);
    }

    #[test]
    fn enter_closes_a_drawn_floor_plan_outline_instead_of_renaming() {
        let (_root, mut shown) = house();
        {
            let view = shown.view_mut();
            view.press_plan(Part::Pick(MODE, 0));
            let plan = view.view3d.get_mut().as_mut().unwrap().plan.as_mut().unwrap();
            plan.draft.outline = vec![
                Vec2::new(0.0, 0.0),
                Vec2::new(6.0, 0.0),
                Vec2::new(6.0, 5.0),
                Vec2::new(0.0, 5.0),
            ];
        }
        shown.send(horizon_input::InputEvent::key(horizon_input::Key::Enter, true));
        let view = shown.view_mut();
        assert!(view.edit.is_none(), "Enter while drawing a floor plan must not open entity rename");
        view.follow_plan();
        let panel = view.view3d.get_mut().as_ref().unwrap().plan.as_ref().unwrap();
        assert_eq!(panel.mode, 1);
        assert!(panel.draft.outline.is_empty());
        assert_eq!(panel.plan.outline.len(), 4);
        assert!((panel.plan.outline[1] - Vec2::new(6.0, 0.0)).length() < 0.01);
    }

    #[test]
    fn clicking_the_middle_of_a_wall_selects_it_in_openings_and_plan_tabs() {
        let (_root, mut shown) = house();
        let area = Rect::new(0.0, 0.0, 1280.0, 720.0);
        // Eye-level camera looking slightly up at the front wall (-4..4 along x, z = -3, height 0..3).
        let camera = ViewCamera::towards(Vec3::new(0.0, 1.3, -10.0), Vec3::new(0.0, 1.6, -3.0));
        let sight = camera.sight(area);
        let mid_wall = sight.on_screen(Vec3::new(0.0, 1.5, -3.0)).unwrap();
        let top_edge = sight.on_screen(Vec3::new(0.0, 3.0, -3.0)).unwrap();
        assert!(mid_wall.distance(top_edge) > 30.0, "test point must be well away from the top edge");

        let view = shown.view_mut();
        view.view3d.get_mut().as_mut().unwrap().stage.camera = camera;
        // Openings tab: clicking the middle of wall 0 selects wall 0 without starting a drag.
        view.press_plan(Part::Pick(TAB, 1));
        assert!(view.begin_plan(mid_wall, area, false));
        let panel = view.view3d.get_mut().as_ref().unwrap().plan.as_ref().unwrap();
        assert_eq!(panel.wall, Some(0));
        assert!(panel.drag.is_none());

        // Plan tab: clicking the middle of wall 0 also selects it, and a hand that trembles moves nothing.
        view.press_plan(Part::Pick(TAB, 0));
        view.view3d.get_mut().as_mut().unwrap().plan.as_mut().unwrap().wall = None;
        assert!(view.begin_plan(mid_wall, area, false));
        let panel = view.view3d.get_mut().as_ref().unwrap().plan.as_ref().unwrap();
        assert_eq!(panel.wall, Some(0));
        assert!(panel.drag.is_none());
        view.drag_plan(mid_wall + Vec2::splat(3.0), area, true, None);
        view.end_plan(true);
        assert_eq!(view.document.as_ref().unwrap().source, HOUSE);

        // The top edge still moves it.
        assert!(view.begin_plan(top_edge, area, false));
        assert!(view.view3d.get_mut().as_ref().unwrap().plan.as_ref().unwrap().drag.is_some());
        view.end_plan(false);
    }

    #[test]
    fn a_crate_in_front_of_a_wall_takes_the_click() {
        let text = format!(
            "{HOUSE}entity Crate {{\n    position: (0, 1.5, -5),\n    PrototypeBlock3D block {{ size: (1, 1, 1) }},\n}}\nentity Behind {{\n    position: (2, 1.5, 0),\n    PrototypeBlock3D block {{ size: (1, 1, 1) }},\n}}\n"
        );
        let root = tempfile::tempdir().unwrap();
        let mut shown = Shown::new(&text);
        shown.view_mut().project = Some(root.path().to_path_buf());
        shown.look();
        shown.view_mut().choose(vec![0]);
        shown.frame();
        let area = Rect::new(0.0, 0.0, 1280.0, 720.0);
        let camera = ViewCamera::towards(Vec3::new(0.0, 1.5, -12.0), Vec3::new(0.0, 1.5, -3.0));
        let sight = camera.sight(area);
        let at_crate = sight.on_screen(Vec3::new(0.0, 1.5, -5.5)).unwrap();
        let beside = sight.on_screen(Vec3::new(2.0, 1.5, -3.0)).unwrap();
        let view = shown.view_mut();
        view.view3d.get_mut().as_mut().unwrap().stage.camera = camera;
        for tab in [0, 1] {
            view.press_plan(Part::Pick(TAB, tab));
            view.view3d.get_mut().as_mut().unwrap().plan.as_mut().unwrap().wall = None;
            assert!(!view.begin_plan(at_crate, area, false), "the crate is left to the ordinary click");
            assert_eq!(view.view3d.get_mut().as_ref().unwrap().plan.as_ref().unwrap().wall, None);
            assert!(view.begin_plan(beside, area, false), "what stands behind the wall doesn't matter");
            assert_eq!(view.view3d.get_mut().as_ref().unwrap().plan.as_ref().unwrap().wall, Some(0));
        }
    }
}
