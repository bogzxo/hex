use glam::{Affine3, Vec2, Vec3};
use horizon::build3d::{PolygonMesh, Selection};
use horizon::components3d;
use horizon::scene_view::CameraSight;
use horizon_core::Rect;
use horizon_ui::{
    Theme,
    look::parts,
    overlay::{Form, Shape},
};

use super::super::block_mesh::{self, Operation};
use super::super::floor_plan::{self, component};
use super::super::{Category, EngineWorkspaceView, gizmos3d, pipeline};
use super::scattering::Offers;
use super::tool_panel::{Line, Part, Tracks, share_of};
use super::{Hold, Viewport3D, plane_meets};

const PART: u8 = 100;
const AMOUNT: u8 = 101;
const EXTRUDE: u8 = 102;
const INSET: u8 = 103;
const BEVEL: u8 = 104;
const CUT: u8 = 105;
const DELETE: u8 = 106;
pub(super) const MATERIAL: u8 = 107;
const TURN: u8 = 108;
const SCALE: u8 = 109;
const CLOSE: u8 = 110;
const APPLY_UV: u8 = 111;

struct Drag {
    origin: Vec3,
    point: Vec3,
    view: Vec3,
    direction: Vec3,
    typed: String,
    draft: Option<PolygonMesh>,
}

pub(super) struct ShapeEdit {
    of: Vec<String>,
    file: String,
    mesh: PolygonMesh,
    materials: Vec<String>,
    mode: usize,
    selection: Option<Selection>,
    amount: f32,
    scale: f32,
    turn: f32,
    visible: bool,
    drag: Option<Drag>,
    fault: Option<String>,
    pub tracks: Tracks,
}

impl ShapeEdit {
    pub fn lines(&self) -> Vec<Line> {
        if !self.visible {
            return vec![];
        }
        let mut lines = vec![
            Line::Title("Edit Shape"),
            Line::Pick(
                PART,
                &["Face", "Edge", "Corner"],
                self.mode,
                "What to select in the viewport",
            ),
        ];
        let Some(selected) = self.selection else {
            lines.push(Line::Note(
                "Click the shape to select a face, edge or corner.".into(),
            ));
            lines.push(Line::Said(
                CLOSE,
                "Close Shape Tools".into(),
                "Return to the scene tools",
            ));
            return lines;
        };
        lines.push(Line::Slide(
            AMOUNT,
            format!("Distance  {:.2} m", self.amount),
            share_of((0.01, 3.0), self.amount),
            "Distance for shape operations",
        ));
        let action = |id, name, hint| (id, String::from(name), hint);
        match selected {
            Selection::Face(face) => {
                lines.push(Line::Buttons(vec![
                    action(EXTRUDE, "Extrude", "Extend the face along its normal"),
                    action(INSET, "Inset", "Create an inset face"),
                ]));
                lines.push(Line::Buttons(vec![
                    action(CUT, "Cut", "Cut off the part in front of the face"),
                    action(DELETE, "Delete", "Dissolve the face into an adjoining face"),
                ]));
                let face = &self.mesh.faces[face];
                let name = self.materials.get(face.material as usize).filter(|asset| !asset.is_empty())
                    .map_or("Default", |asset| super::super::document::stem_of(asset));
                lines.push(Line::Menu(MATERIAL, "Material", name.into(), "Choose a project material for this face"));
                lines.push(Line::Slide(
                    SCALE,
                    format!("UV Size  {:.2} m", self.scale),
                    share_of((0.1, 8.0), self.scale),
                    "Size of one texture repeat",
                ));
                lines.push(Line::Slide(
                    TURN,
                    format!("UV Turn  {:.0} deg", self.turn),
                    self.turn / 360.0,
                    "Rotate the texture",
                ));
                lines.push(Line::Said(APPLY_UV, "Apply UV".into(), "Apply the texture size and turn to this face"));
            }
            Selection::Edge(_, _) => {
                lines.push(Line::Buttons(vec![
                    action(BEVEL, "Bevel", "Chamfer this convex edge"),
                    action(DELETE, "Delete", "Dissolve the edge between coplanar faces"),
                ]));
            }
            Selection::Corner(_) => lines.push(Line::Buttons(vec![action(
                DELETE,
                "Delete",
                "Remove the corner and close the hole",
            )])),
        }
        if let Some(fault) = &self.fault {
            lines.push(Line::Note(fault.clone()));
        }
        lines.push(Line::Said(
            CLOSE,
            "Close Shape Tools".into(),
            "Return to the scene tools",
        ));
        lines
    }

    pub fn visible(&self) -> bool {
        self.visible
    }
}

impl EngineWorkspaceView {
    pub(in super::super) fn edit_shape(&mut self) {
        let Some(index) = self.selected() else { return };
        let (Some(root), Some(document), Some(view)) =
            (&self.project, &mut self.document, self.view3d.get_mut())
        else {
            return;
        };
        if self.running || document.entities[index].locked(&document.source) {
            return;
        }
        if block_mesh::file(document, index).is_some_and(|file| !file.is_empty()) {
            self.follow_shape();
            if let Some(shape) = self
                .view3d
                .get_mut()
                .as_mut()
                .and_then(|view| view.shape_edit.as_mut())
            {
                shape.visible = true;
            }
            return;
        }
        if !view.scene.is_up_to_date(document) {
            view.scene.read(document);
        }
        let result = view
            .scene
            .id_of(index)
            .ok_or_else(|| "The entity has no scene object.".to_owned())
            .and_then(|id| block_mesh::convert(root, document, index, &view.scene.world, id));
        if result.is_ok() {
            self.follow_shape();
            self.follow_plan();
        }
        self.result(result);
    }

    pub(super) fn follow_shape(&mut self) {
        let index = self
            .selected()
            .filter(|_| !self.running && self.chosen().len() == 1);
        let (Some(root), Some(document), Some(view), Some(index)) =
            (&self.project, &self.document, self.view3d.get_mut(), index)
        else {
            if let Some(view) = self.view3d.get_mut() {
                if view
                    .shape_edit
                    .take()
                    .is_some_and(|shape| shape.drag.is_some())
                {
                    components3d::end_building_preview(&mut view.scene.world);
                }
            }
            return;
        };
        let Some(file) = block_mesh::file(document, index).filter(|file| !file.is_empty()) else {
            view.shape_edit = None;
            return;
        };
        if document.entities[index].locked(&document.source) || disabled(document, index) {
            view.shape_edit = None;
            return;
        }
        if !view.scene.is_up_to_date(document) {
            view.scene.read(document);
        }
        let materials = view.scene.id_of(index).and_then(|id| view.scene.world.get::<components3d::BlockMesh3D>(id))
            .map_or_else(Vec::new, |block| block.materials.clone());
        let of = pipeline::path(document, index);
        if view
            .shape_edit
            .as_ref()
            .is_some_and(|shape| shape.of == of && shape.file == file && shape.materials == materials)
        {
            return;
        }
        match block_mesh::read(root, &file) {
            Ok(mesh) => {
                let visible = view
                    .shape_edit
                    .as_ref()
                    .filter(|old| old.of == of)
                    .is_none_or(|old| old.visible);
                let mode = view
                    .shape_edit
                    .as_ref()
                    .filter(|old| old.of == of)
                    .map_or(0, |old| old.mode);
                let selection = view.shape_edit.as_ref().filter(|old| old.of == of && old.mesh.vertices == mesh.vertices)
                    .and_then(|old| match old.selection {
                        Some(Selection::Face(face)) if old.mesh.faces.get(face).zip(mesh.faces.get(face))
                            .is_some_and(|(a, b)| a.corners == b.corners) => Some(Selection::Face(face)),
                        _ => None,
                    });
                let (scale, turn) = if let Some(Selection::Face(face)) = selection {
                    (mesh.faces[face].uv_size.x, mesh.faces[face].uv_turn)
                } else { (1.0, 0.0) };
                view.shape_edit = Some(ShapeEdit {
                    of,
                    file,
                    mesh,
                    materials,
                    visible,
                    mode,
                    selection,
                    amount: 0.25,
                    scale,
                    turn,
                    drag: None,
                    fault: None,
                    tracks: Vec::new(),
                });
            }
            Err(_) => view.shape_edit = None,
        }
    }

    pub(super) fn press_shape(&mut self, part: Part) {
        if part == Part::Press(MATERIAL) {
            return self.offer(Offers::ShapeMaterials);
        }
        let Some(index) = self.selected() else { return };
        let (Some(root), Some(document), Some(view)) =
            (&self.project, &mut self.document, self.view3d.get_mut())
        else {
            return;
        };
        let Some(edit) = &mut view.shape_edit else {
            return;
        };
        if part == Part::Press(CLOSE) {
            edit.visible = false;
            return;
        }
        if let Part::Pick(PART, choice) = part {
            edit.mode = usize::from(choice);
            edit.selection = None;
            return;
        }
        let Some(selected) = edit.selection else {
            return;
        };
        let mut mesh = edit.mesh.clone();
        let op = match (part, selected) {
            (Part::Press(EXTRUDE), _) => Operation::Extrude(edit.amount),
            (Part::Press(INSET), _) => Operation::Inset(edit.amount),
            (Part::Press(BEVEL), _) => Operation::Bevel(edit.amount),
            (Part::Press(DELETE), _) => Operation::Delete,
            (Part::Press(CUT), Selection::Face(face)) => {
                let Some(normal) = mesh.face_normal(face) else {
                    return;
                };
                let polygon = &mesh.faces[face];
                let point = mesh.vertices[polygon.corners[0] as usize] - normal * edit.amount;
                Operation::Cut(point, normal, polygon.material)
            }
            (Part::Press(APPLY_UV), Selection::Face(face)) => {
                Operation::Material(mesh.faces[face].material, Vec2::splat(edit.scale), edit.turn)
            }
            _ => return,
        };
        let result = block_mesh::apply(&mut mesh, selected, op)
            .and_then(|_| block_mesh::save(root, document, index, &mesh));
        edit.fault = result.as_ref().err().cloned();
        self.result(result);
    }

    pub(super) fn shape_material_offers(&self) -> Vec<(String, String)> {
        self.dock().files.iter().filter(|file| Category::path(file) == Some(Category::Materials))
            .map(|file| {
                let path = self.reference(file);
                (path.clone(), path)
            }).collect()
    }

    pub(super) fn take_shape_material(&mut self, asset: &str) {
        let Some(index) = self.selected() else { return };
        let (Some(root), Some(document), Some(view)) = (&self.project, &mut self.document, self.view3d.get_mut()) else { return };
        let Some(edit) = view.shape_edit.as_mut().filter(|edit| edit.of == pipeline::path(document, index)) else { return };
        let Some(Selection::Face(face)) = edit.selection else { return };
        let mut mesh = edit.mesh.clone();
        let mut materials = edit.materials.clone();
        materials.resize(mesh.materials.len(), String::new());
        let result = (|| {
            let old = usize::from(mesh.faces[face].material);
            let slot = if let Some(slot) = materials.iter().position(|known| known == asset) {
                slot
            } else if materials[old].is_empty() && mesh.faces.iter().filter(|polygon| usize::from(polygon.material) == old).count() == 1 {
                materials[old] = asset.to_owned();
                old
            } else {
                let slot = materials.len();
                if u8::try_from(slot).is_err() {
                    return Err("This block already has 256 material slots.".to_owned());
                }
                materials.push(asset.to_owned());
                mesh.materials.push(format!("Slot {slot}"));
                slot
            };
            let uv = &mesh.faces[face];
            let operation = Operation::Material(slot as u8, uv.uv_size, uv.uv_turn);
            block_mesh::apply(&mut mesh, Selection::Face(face), operation)?;
            block_mesh::paint_face(root, document, index, &mesh, &materials)
        })();
        edit.fault = result.as_ref().err().cloned();
        self.result(result);
    }

    pub(super) fn slide_shape(&mut self, which: u8, x: f32) {
        let Some(edit) = self
            .view3d
            .get_mut()
            .as_mut()
            .and_then(|view| view.shape_edit.as_mut())
        else {
            return;
        };
        let Some((_, track)) = edit.tracks.iter().find(|(id, _)| *id == which) else {
            return;
        };
        let share = parts::share_at(*track, x);
        match which {
            AMOUNT => edit.amount = (0.01 + share * 2.99).max(0.01),
            SCALE => edit.scale = 0.1 + share * 7.9,
            TURN => edit.turn = (share * 360.0).round(),
            _ => {}
        }
    }

    pub(super) fn begin_shape(&mut self, point: Vec2, area: Rect) -> bool {
        let Some(index) = self.selected() else {
            return false;
        };
        let (Some(document), Some(view)) = (&self.document, self.view3d.get_mut()) else {
            return false;
        };
        let Some(edit) = view.shape_edit.as_mut().filter(|edit| edit.visible) else {
            return false;
        };
        let place: Affine3 = document.world3(index).into();
        let back = place.inverse();
        if !back.is_finite() {
            return false;
        }
        let sight = view.stage.sight(area);
        let ray = sight.ray(point);
        let local = (back.transform_point3(ray.0), back.transform_vector3(ray.1));
        let Some((face, hit)) = pick_face(&edit.mesh, local) else {
            edit.selection = None;
            return false;
        };
        let corners = &edit.mesh.faces[face].corners;
        let world_point = |id| place.transform_point3(edit.mesh.vertices[id as usize]);
        let nearest = match edit.mode {
            0 => Some(Selection::Face(face)),
            1 => gizmos3d::edge_at(&sight, corners, world_point, point, 15.0)
                .map(|(a, b)| Selection::Edge(a, b)),
            _ => corners
                .iter()
                .filter_map(|&id| {
                    Some((
                        id,
                        sight.on_screen(world_point(id))?.distance_squared(point),
                    ))
                })
                .filter(|(_, d)| *d <= 15.0 * 15.0)
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .map(|(id, _)| Selection::Corner(id)),
        };
        edit.selection = nearest;
        edit.fault = None;
        if let Some(Selection::Face(face)) = nearest {
            (edit.scale, edit.turn) = (edit.mesh.faces[face].uv_size.x, edit.mesh.faces[face].uv_turn);
        }
        if nearest.is_none() {
            return true;
        }
        let view_normal = sight.camera().ahead();
        let world_hit = place.transform_point3(hit);
        let direction = edit.mesh.face_normal(face).unwrap_or(Vec3::Y);
        edit.drag = Some(Drag {
            origin: hit,
            point: world_hit,
            view: view_normal,
            direction,
            typed: String::new(),
            draft: None,
        });
        view.take_hold(Hold::ShapeEdit, point);
        true
    }

    pub(super) fn drag_shape(&mut self, point: Vec2, area: Rect, free: bool, typed: Option<char>) {
        let Some(index) = self.selected() else { return };
        let (Some(document), Some(view)) = (&self.document, self.view3d.get_mut()) else {
            return;
        };
        let Some(edit) = view.shape_edit.as_mut() else {
            return;
        };
        let (Some(selected), Some(drag)) = (edit.selection, &mut edit.drag) else {
            return;
        };
        let Some(id) = view.scene.id_of(index) else {
            return;
        };
        let Some(hit) = plane_meets(view.stage.ray(point, area), drag.point, drag.view) else {
            return;
        };
        if let Some(key) = typed {
            if key == '\u{8}' {
                drag.typed.pop();
            } else {
                drag.typed.push(key);
            }
        }
        let back: Affine3 = document.world3(index).inverse().into();
        let delta = if drag.typed.is_empty() {
            let by = back.transform_point3(hit) - drag.origin;
            view.grid
                .filter(|_| !free)
                .map_or(by, |snap| (by / snap).round() * snap)
        } else if let Ok(distance) = drag.typed.parse::<f32>() {
            drag.direction * distance
        } else {
            return;
        };
        let mut mesh = edit.mesh.clone();
        let result = block_mesh::apply(&mut mesh, selected, Operation::Move(delta));
        match result {
            Ok(()) if mesh != edit.mesh => {
                components3d::preview_block(&mut view.scene.world, id, mesh.clone());
                drag.draft = Some(mesh);
                edit.fault = None;
            }
            Ok(()) => {
                drag.draft = None;
                components3d::end_building_preview(&mut view.scene.world);
            }
            Err(why) => edit.fault = Some(why),
        }
        components3d::show_buildings(&mut view.scene.world);
    }

    pub(super) fn end_shape(&mut self, keep: bool) {
        let index = self.selected();
        let (Some(root), Some(index), Some(document), Some(view)) = (
            &self.project,
            index,
            &mut self.document,
            self.view3d.get_mut(),
        ) else {
            return;
        };
        let Some(drag) = view.shape_edit.as_mut().and_then(|edit| edit.drag.take()) else {
            return;
        };
        components3d::end_building_preview(&mut view.scene.world);
        let result = if keep {
            drag.draft.map_or(Ok(()), |mesh| {
                block_mesh::save(root, document, index, &mesh)
            })
        } else {
            Ok(())
        };
        self.result(result);
    }
}

fn disabled(document: &super::super::document::Document, index: usize) -> bool {
    let Some(part) = component(document, index, block_mesh::BLOCK_MESH) else {
        return true;
    };
    let fields = &document.entities[index].components[part].fields;
    super::super::document::field_value(fields, &document.source, &["enabled"])
        .is_some_and(|value| value.trim() == "false")
}

fn pick_face(mesh: &PolygonMesh, (origin, ray): (Vec3, Vec3)) -> Option<(usize, Vec3)> {
    mesh.faces
        .iter()
        .enumerate()
        .filter_map(|(face, polygon)| {
            let normal = mesh.face_normal(face)?;
            if normal.dot(ray) >= -1e-6 {
                return None;
            }
            let points = polygon
                .corners
                .iter()
                .map(|&i| mesh.vertices[i as usize])
                .collect::<Vec<_>>();
            let hit = plane_meets((origin, ray), points[0], normal)?;
            let axis = (points[1] - points[0]).try_normalize()?;
            let v = normal.cross(axis);
            let point = |p: Vec3| Vec2::new((p - hit).dot(axis), (p - hit).dot(v));
            let points = points.iter().map(|&p| point(p)).collect::<Vec<_>>();
            let inside =
                points
                    .iter()
                    .zip(points.iter().cycle().skip(1))
                    .fold(false, |inside, (&a, &b)| {
                        inside
                            ^ ((a.y > 0.0) != (b.y > 0.0)
                                && (b.x - a.x) * -a.y / (b.y - a.y) + a.x > 0.0)
                    });
            inside.then_some((face, hit))
        })
        .min_by(|a, b| {
            origin
                .distance_squared(a.1)
                .total_cmp(&origin.distance_squared(b.1))
        })
}

impl Viewport3D {
    pub(super) fn shape_outlines(&self, place: Affine3, theme: &Theme) -> Vec<Shape> {
        let Some(edit) = self.shape_edit.as_ref().filter(|edit| edit.visible) else {
            return Vec::new();
        };
        let mesh = edit
            .drag
            .as_ref()
            .and_then(|drag| drag.draft.as_ref())
            .unwrap_or(&edit.mesh);
        let world = |i: u32| place.transform_point3(mesh.vertices[i as usize]);
        let mut shapes = mesh
            .faces
            .iter()
            .map(|face| {
                let places = face.corners.iter().copied().map(world).collect();
                Shape::new(Form::Line {
                    places,
                    is_closed: true,
                })
                .lined(1.0, theme.text.with_alpha(0.3))
            })
            .collect::<Vec<_>>();
        if let Some(selected) = edit
            .selection
            .and_then(|selected| mesh.selection(selected).ok())
        {
            let places = selected.into_iter().map(world).collect::<Vec<_>>();
            if places.len() == 1 {
                shapes.push(
                    Shape::new(Form::Dot {
                        at: places[0],
                        size: 6.0,
                    })
                    .filled(theme.accent),
                );
            } else {
                shapes.push(
                    Shape::new(Form::Line {
                        is_closed: places.len() > 2,
                        places,
                    })
                    .lined(2.0, theme.accent),
                );
            }
        }
        shapes
    }
}
