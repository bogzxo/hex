use glam::{Affine3, Vec2, Vec3, Vec3Swizzles};
use horizon::build3d::{FloorPlan, Opening, Room};
use horizon::components3d;
use horizon_core::Rect;
use horizon_ui::{
    Theme,
    look::parts,
    overlay::{Form, Shape},
};

use super::super::document::Document;
use super::super::floor_plan::{self, PLAN, component};
use super::super::{EngineWorkspaceView, pipeline};
use super::tool_panel::{Line, Part, Tracks, share_of};
use super::{Hold, Viewport3D, plane_meets};

const TAB: u8 = 80;
const MODE: u8 = 81;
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
const MOVE_WALL: u8 = 95;
const EDIT_SHAPE: u8 = 96;
const ROOFS: &[&str] = &["None", "Flat", "Gable", "Hip"];
const FIELDS: &[(u8, &str, &str, f32, f32)] = &[
    (HEIGHT, "height", "Height", 1.5, 8.0),
    (THICKNESS, "thickness", "Thickness", 0.05, 1.5),
    (FLOORS, "floors", "Floors", 1.0, 12.0),
    (PITCH, "roof_pitch", "Roof Pitch", 5.0, 75.0),
    (OVERHANG, "roof_overhang", "Overhang", 0.0, 2.5),
];

#[derive(Default)]
struct Draft {
    outline: Vec<Vec2>,
    inner_start: Option<Vec2>,
}

struct Drag {
    before: String,
    revision: u64,
    from: Vec2,
    plan: FloorPlan,
    wall: u32,
    typed: String,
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
    faults: Vec<String>,
    collision: bool,
    pub tracks: Tracks,
}

impl PlanPanel {
    pub fn handles(&self) -> bool {
        self.tab == 0 && self.mode == 1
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
                if let Some(wall) = self.wall.and_then(|wall| self.plan.wall(wall)) {
                    lines.push(Line::Note(format!(
                        "Selected wall  {:.2} m",
                        wall[0].distance(wall[1])
                    )));
                    lines.push(Line::Buttons(vec![
                        (
                            DELETE,
                            "Delete Wall".into(),
                            "Remove the wall and flag its openings",
                        ),
                        (
                            MOVE_WALL,
                            "Move Wall".into(),
                            "Move the selected wall by one grid step",
                        ),
                    ]));
                }
                lines.push(Line::Said(
                    EDIT_SHAPE,
                    "Edit Shape".into(),
                    "Turn this floor plan into an editable solid",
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
                    lines.push(Line::Note(format!("{}  {:.1} m2", room.name, room.area)));
                }
            }
            1 => {
                lines.push(Line::Slide(
                    FLOOR,
                    format!("Floor  {}", self.floor + 1),
                    share_of(
                        (0.0, self.plan.floors.saturating_sub(1).max(1) as f32),
                        self.floor as f32,
                    ),
                    "Floor for new openings",
                ));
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
            PITCH => " deg",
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
    pub(in crate::engine) fn rooms_for_inspector(&self) -> Vec<(String, f32)> {
        let (Some(doc), Some(index)) = (&self.document, self.selected()) else { return Vec::new() };
        let held = self.view3d.borrow();
        let Some(plan) = held.as_ref().and_then(|view| view.plan.as_ref()).filter(|plan| {
            plan.seen == doc.revision() && plan.of == pipeline::path(doc, index)
        }) else { return Vec::new() };
        plan.rooms.iter().map(|room| {
            let name = if plan.plan.floors > 1 { format!("Floor {}  {}", room.floor + 1, room.name) } else { room.name.clone() };
            (name, room.area)
        }).collect()
    }

    pub(super) fn follow_plan(&mut self) {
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
            panel.faults = faults;
            panel.collision = collision;
            panel.floor = panel.floor.min(panel.plan.floors.saturating_sub(1));
            return;
        }
        let mode = usize::from(!plan.outline.is_empty());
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
        let grid = view.grid.unwrap_or(0.25);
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
                        |_, along| (i32::MAX as u32, along),
                    );
                    if result.is_ok() {
                        panel.mode = 1;
                        panel.draft = Draft::default();
                    }
                    result
                })
            }
            Part::Press(DELETE) => remove_wall(document, index, panel),
            Part::Press(MOVE_WALL) => panel
                .wall
                .ok_or_else(|| "Select a wall first".to_owned())
                .and_then(|wall| floor_plan::move_wall(&panel.plan, wall, grid))
                .and_then(|next| floor_plan::write_plan(document, index, &next, true)),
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
        let Some(at) = local_point(place, sight.ray(point)) else {
            return false;
        };
        let snap = |at: Vec2| grid.map_or(at, |step| (at / step).round() * step);
        let at = if drawing { snap(at) } else { at };
        if drawing && panel.mode == 0 {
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
        if drawing {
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
        let elevation = panel.floor as f32 * panel.plan.height + panel.plan.height;
        let walls =
            floor_plan::walls(&panel.plan.outline).chain(panel.plan.inner_walls.iter().copied());
        let found = walls
            .enumerate()
            .filter_map(|(index, [a, b])| {
                let a = sight.on_screen(place.transform_point3(Vec3::new(a.x, elevation, a.y)))?;
                let b = sight.on_screen(place.transform_point3(Vec3::new(b.x, elevation, b.y)))?;
                let t = ((point - a).dot(b - a) / a.distance_squared(b).max(1e-5)).clamp(0.0, 1.0);
                let distance = point.distance_squared(a.lerp(b, t));
                (distance < 14.0 * 14.0).then_some((index as u32, distance))
            })
            .min_by(|a, b| a.1.total_cmp(&b.1));
        let Some((wall, _)) = found else {
            return false;
        };
        panel.wall = Some(wall);
        if panel.tab == 0 {
            panel.drag = Some(Drag {
                before: document.source.clone(),
                revision: document.revision(),
                from: at,
                plan: panel.plan.clone(),
                wall,
                typed: String::new(),
            });
            if let Some(id) = view.scene.id_of(index) {
                components3d::preview_plan(&mut view.scene.world, id);
            }
            view.take_hold(Hold::Plan, point);
        }
        true
    }

    pub(super) fn drag_plan(&mut self, point: Vec2, area: Rect, free: bool, typed: Option<char>) {
        let Some(index) = self.selected() else { return };
        let (Some(document), Some(view)) = (&mut self.document, self.view3d.get_mut()) else {
            return;
        };
        let Some(drag) = view.plan.as_mut().and_then(|plan| plan.drag.as_mut()) else {
            return;
        };
        if drag.revision != document.revision() {
            view.plan.as_mut().unwrap().drag = None;
            return;
        }
        let Some([a, b]) = drag.plan.wall(drag.wall) else {
            return;
        };
        let Some(at) = local_point(document.world3(index).into(), view.stage.ray(point, area))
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
        let Ok(next) = floor_plan::move_wall(&drag.plan, drag.wall, metres) else {
            return;
        };
        let result = floor_plan::write_plan(document, index, &next, false);
        drag.revision = document.revision();
        self.result(result);
    }

    pub(super) fn end_plan(&mut self, keep: bool) {
        let Some(view) = self.view3d.get_mut().as_mut() else {
            return;
        };
        let Some(panel) = &mut view.plan else { return };
        let drag = panel.drag.take();
        if drag.is_some() {
            components3d::end_building_preview(&mut view.scene.world);
        }
        let before = drag.map(|drag| drag.before).or_else(|| panel.before.take());
        let (Some(before), Some(document)) = (before, &mut self.document) else {
            return;
        };
        if keep {
            document.finish_edit(before);
        } else {
            document.cancel_edit(before);
        }
        self.result(Ok(()));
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
            (i32::MAX as u32, along)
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

fn local_point(place: Affine3, ray: (Vec3, Vec3)) -> Option<Vec2> {
    let back = place.inverse();
    if !back.is_finite() {
        return None;
    }
    let ray = (back.transform_point3(ray.0), back.transform_vector3(ray.1));
    plane_meets(ray, Vec3::ZERO, Vec3::Y).map(|point| point.xz())
}

impl Viewport3D {
    pub(super) fn plan_shapes(
        &self,
        document: &Document,
        index: usize,
        theme: &Theme,
    ) -> Vec<Shape> {
        let Some(panel) = &self.plan else {
            return Vec::new();
        };
        let place: Affine3 = document.world3(index).into();
        let top = panel.plan.height * (panel.floor + 1) as f32;
        let point = |at: Vec2, top| place.transform_point3(Vec3::new(at.x, top, at.y));
        let mut shapes = Vec::new();
        if panel.tab == 0 && panel.mode == 0 {
            for pair in panel.draft.outline.windows(2) {
                shapes.push(
                    Shape::new(Form::Line {
                        places: vec![point(pair[0], 0.0), point(pair[1], 0.0)],
                        is_closed: false,
                    })
                    .lined(2.0, theme.accent),
                );
            }
            for &at in &panel.draft.outline {
                shapes.push(
                    Shape::new(Form::Dot {
                        at: point(at, 0.0),
                        size: 5.0,
                    })
                    .filled(theme.accent),
                );
            }
            return shapes;
        }
        for (i, [a, b]) in floor_plan::walls(&panel.plan.outline)
            .chain(panel.plan.inner_walls.iter().copied())
            .enumerate()
        {
            let selected = panel.wall == Some(i as u32);
            let ink = if selected {
                theme.accent
            } else {
                theme.muted
            };
            shapes.push(
                Shape::new(Form::Line {
                    places: vec![point(a, top), point(b, top)],
                    is_closed: false,
                })
                .lined(if selected { 2.5 } else { 1.0 }, ink),
            );
        }
        if let Some(at) = panel.draft.inner_start {
            shapes.push(
                Shape::new(Form::Dot {
                    at: point(at, 0.0),
                    size: 5.0,
                })
                .filled(theme.accent),
            );
        }
        shapes
    }
}
