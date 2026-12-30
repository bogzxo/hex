//! Selection and tools for editable block faces, edges and corners.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::Instant;

use glam::{Affine3, Quat, Vec2, Vec3};
use horizon::build3d::{PolygonMesh, Selection};
use horizon::components3d;
use horizon::scene_view::CameraSight;
use horizon_core::Rect;
use horizon_ui::{
    Theme,
    look::parts,
    overlay::{Form, Handles, Shape, line_meets, stepped},
};

use super::super::block_mesh::{self, Operation};
use super::super::document::Document;
use super::super::file_editor::ProjectTask;
use super::super::world3d::DocumentWorld3D;
use super::super::saves::ShapeSave;
use super::super::floor_plan::{self, component};
use super::super::{Category, EngineWorkspaceView, gizmos3d, pipeline};
use super::scattering::Offers;
use super::tool_panel::{Line, Part, Tracks, share_of};
use super::{Grasp, Hold, OverScene, Viewport3D, plane_meets};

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
const PULL: u8 = 112;

struct Drag {
    at: Vec3,
    axis: usize,
    direction: Vec3,
    from: f32,
    extrude: bool,
    distance: f32,
    typed: String,
    draft: Option<PolygonMesh>,
}

pub(super) struct ShapeTarget {
    of: Vec<String>,
    reading: Option<(String, Receiver<Result<PolygonMesh, String>>)>,
    unreadable: Option<(String, String)>,
}

impl ShapeTarget {
    fn new(of: Vec<String>) -> Self {
        Self { of, reading: None, unreadable: None }
    }
}

pub(super) struct ShapeEdit {
    of: Vec<String>,
    file: String,
    mesh: PolygonMesh,
    materials: Vec<String>,
    mode: usize,
    selection: Option<Selection>,
    extrude: bool,
    amount: f32,
    scale: f32,
    turn: f32,
    drag: Option<Drag>,
    fault: Option<String>,
    pub tracks: Tracks,
}

impl ShapeEdit {
    pub fn lines(&self) -> Vec<Line> {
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
                lines.push(Line::Pick(PULL, &["Move", "Extrude"], usize::from(self.extrude), "What dragging the face does"));
                lines.push(Line::Buttons(vec![
                    action(EXTRUDE, "Apply Extrude", "Extend the face by the distance above"),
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
                    format!("UV Turn  {:.0}°", self.turn),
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

    fn stand(&self, place: Affine3, own: Quat) -> Option<gizmos3d::Stand> {
        let vertex = |id: u32| self.mesh.vertices[id as usize];
        let (origin, axes) = match self.selection? {
            Selection::Face(face) => {
                let corners = &self.mesh.faces.get(face)?.corners;
                let middle = corners.iter().copied().map(vertex).sum::<Vec3>() / corners.len() as f32;
                let normal = place.transform_vector3(self.mesh.face_normal(face)?).try_normalize()?;
                (middle, Quat::from_rotation_arc(Vec3::X, normal))
            }
            Selection::Edge(a, b) => ((vertex(a) + vertex(b)) * 0.5, own),
            Selection::Corner(id) => (vertex(id), own),
        };
        let at = place.transform_point3(origin);
        Some(gizmos3d::Stand { at, origin: at, axes, own, block: None, middle: Vec3::ZERO, hole: None })
    }

    fn axes(&self) -> usize {
        if self.extrude && matches!(self.selection, Some(Selection::Face(_))) {
            1
        } else {
            3
        }
    }
}

impl EngineWorkspaceView {
    pub(in super::super) fn edit_shape(&mut self) {
        let Some(index) = self.selected() else { return };
        let (Some(document), Some(view)) = (&self.document, self.view3d.get_mut()) else {
            return;
        };
        if self.running || document.entities[index].locked(&document.source) {
            return;
        }
        view.keep_scene_tool(super::SceneTool::Shape);
        let of = pipeline::path(document, index);
        if block_mesh::file(document, index).is_some_and(|file| !file.is_empty()) {
            view.shape_target = Some(ShapeTarget::new(of));
            self.follow_shape();
        } else {
            self.start_shape_change(Some(of), move |root, document| {
                let mut scene = DocumentWorld3D::new(root);
                scene.read(document);
                let id = scene.id_of(index).ok_or("The entity has no scene object.")?;
                block_mesh::convert(root, document, index, &scene.world, id)
            });
        }
    }

    fn start_shape_change(
        &mut self,
        open: Option<Vec<String>>,
        work: impl FnOnce(&Path, &mut Document) -> Result<(), String> + Send + 'static,
    ) {
        let (Some(root), Some(document), Some(view)) =
            (&self.project, &self.document, self.view3d.get_mut())
        else {
            return;
        };
        if self.saves.shape_save.is_some() {
            self.result(Err("A shape change is still being saved.".into()));
            return;
        }
        let path = document.path.clone();
        let snapshot = (root.clone(), path.clone(), document.source.clone());
        let mut task = ProjectTask::default();
        match task.start_with(snapshot, move |(root, path, source)| {
            Document::parse(path, source).and_then(|mut draft| {
                work(&root, &mut draft)?;
                Ok(draft.source)
            })
        }) {
            Ok(()) => {
                view.shape_writing = true;
                self.saves.shape_failure.take_if(|(file, _)| *file == path);
                self.saves.shape_save = Some(ShapeSave { path, revision: document.revision(), open, task, save_scene: false, discarded: false });
            }
            Err((_, why)) => self.result(Err(why)),
        }
    }

    pub(in crate::engine) fn shape_saving_path(&self) -> Option<PathBuf> {
        self.saves.shape_save.as_ref().filter(|save| !save.discarded).map(|save| save.path.clone())
    }

    pub(in crate::engine) fn take_shape_change(&mut self, until: Option<Instant>) -> Option<(PathBuf, bool, Result<(), String>)> {
        let result = self.saves.shape_save.as_mut()?.task.finish(until)?;
        let save = self.saves.shape_save.take().unwrap();
        let shown = self.document.as_ref().is_some_and(|doc| doc.path == save.path);
        let view = self.view3d.get_mut().as_mut().filter(|view| view.path == save.path);
        let document = if shown { self.document.as_mut() } else { self.open_documents.get_mut(&save.path) };
        if save.discarded {
            return None;
        }
        let result = result.and_then(|written| written).and_then(|source| {
            let document = document.filter(|doc| (!shown || !self.running) && doc.revision() == save.revision)
                .ok_or("The scene changed while the shape was saving. Apply the edit again.")?;
            document.change_text(source)
        });
        if let Some(view) = view {
            view.shape_writing = false;
            components3d::end_building_preview(&mut view.scene.world);
            if let Some((draft, _)) = view.shape_draft.take()
                && result.is_ok()
                && let Some(edit) = view.shape_edit.as_mut()
            {
                edit.mesh = draft;
                edit.selection = edit.selection.filter(|part| edit.mesh.selection(*part).is_ok());
            }
            if result.is_ok() && let Some(of) = save.open {
                view.shape_target = Some(ShapeTarget::new(of));
            }
            if let Some(edit) = &mut view.shape_edit {
                edit.fault = result.as_ref().err().cloned();
            }
        }
        Some((save.path, save.save_scene, result))
    }

    pub(in crate::engine) fn discard_shape_change(&mut self, path: &Path) {
        if let Some(save) = self.saves.shape_save.as_mut().filter(|save| save.path == path) {
            save.discarded = true;
            save.save_scene = false;
            if let Some(view) = self.view3d.get_mut().as_mut()
                && view.path == path
            {
                view.shape_writing = false;
                view.clear_shape_tools();
                components3d::end_building_preview(&mut view.scene.world);
            }
        }
    }

    pub(super) fn follow_shape(&mut self) -> bool {
        let index = self
            .selected()
            .filter(|_| !self.running && self.chosen().len() == 1);
        let (Some(root), Some(document), Some(view), Some(index)) =
            (&self.project, &self.document, self.view3d.get_mut(), index)
        else {
            if let Some(view) = self.view3d.get_mut() {
                view.clear_shape_tools();
            }
            return false;
        };
        let Some(target) = &view.shape_target else { return false };
        let of = pipeline::path(document, index);
        if target.of != of || document.entities[index].locked(&document.source) || disabled(document, index) {
            view.clear_shape_tools();
            return false;
        }
        let Some(file) = block_mesh::file(document, index).filter(|file| !file.is_empty()) else {
            view.clear_shape_tools();
            return false;
        };
        if target.unreadable.as_ref().is_some_and(|(old, _)| old == &file) {
            return false;
        }
        if !view.scene.is_up_to_date(document) {
            view.scene.read(document);
        }
        let materials = view.scene.id_of(index).and_then(|id| view.scene.world.get::<components3d::BlockMesh3D>(id))
            .map_or_else(Vec::new, |block| block.materials.clone());
        if view
            .shape_edit
            .as_ref()
            .is_some_and(|shape| shape.of == of && shape.file == file && shape.materials == materials)
        {
            return false;
        }
        let target = view.shape_target.as_mut().unwrap();
        let answer = if let Some((_, receive)) = target.reading.as_ref().filter(|(old, _)| old == &file) {
            match receive.try_recv() {
                Ok(result) => result,
                Err(TryRecvError::Empty) => return false,
                Err(TryRecvError::Disconnected) => Err("Reading the shape stopped before finishing.".into()),
            }
        } else {
            let (send, receive) = channel();
            let (root, path) = (root.clone(), file.clone());
            match std::thread::Builder::new().name("hex-shape-read".into()).spawn(move || {
                let _ = send.send(block_mesh::read(&root, &path));
            }) {
                Ok(_) => {
                    target.reading = Some((file, receive));
                    return false;
                }
                Err(why) => Err(format!("Can't start reading the shape. {why}")),
            }
        };
        target.reading = None;
        match answer {
            Ok(mesh) => {
                let previous = view.shape_edit.as_ref().filter(|old| old.of == of);
                let (mode, extrude, amount) = previous.map_or((0, false, 0.25), |old| (old.mode, old.extrude, old.amount));
                let selection = previous.filter(|old| {
                    old.mesh.vertices.len() == mesh.vertices.len()
                        && old.mesh.faces.len() == mesh.faces.len()
                        && old.mesh.faces.iter().zip(&mesh.faces).all(|(a, b)| a.corners == b.corners)
                }).and_then(|old| old.selection);
                let (scale, turn) = if let Some(Selection::Face(face)) = selection {
                    (mesh.faces[face].uv_size.x, mesh.faces[face].uv_turn)
                } else { (1.0, 0.0) };
                view.shape_edit = Some(ShapeEdit {
                    of,
                    file,
                    mesh,
                    materials,
                    mode,
                    selection,
                    extrude,
                    amount,
                    scale,
                    turn,
                    drag: None,
                    fault: None,
                    tracks: Vec::new(),
                });
            }
            Err(why) => {
                view.shape_edit = None;
                target.unreadable = Some((file, why));
            }
        }
        true
    }

    pub(super) fn press_shape(&mut self, part: Part) {
        if self.saves.shape_save.is_some() {
            return;
        }
        if part == Part::Press(MATERIAL) {
            return self.offer(Offers::ShapeMaterials);
        }
        let Some(index) = self.selected() else { return };
        let Some(view) = self.view3d.get_mut() else { return };
        if part == Part::Press(CLOSE) {
            view.clear_shape_tools();
            return;
        }
        let Some(edit) = &mut view.shape_edit else {
            return;
        };
        if let Part::Pick(PART, choice) = part {
            edit.mode = usize::from(choice);
            edit.selection = None;
            return;
        }
        if let Part::Pick(PULL, choice) = part {
            edit.extrude = choice == 1;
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
        let result = block_mesh::apply(&mut mesh, selected, op);
        edit.fault = result.as_ref().err().cloned();
        match result {
            Ok(()) => self.start_shape_change(None, move |root, document| {
                block_mesh::save(root, document, index, &mesh)
            }),
            Err(why) => self.result(Err(why)),
        }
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
        let (Some(document), Some(view)) = (&self.document, self.view3d.get_mut()) else { return };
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
            block_mesh::apply(&mut mesh, Selection::Face(face), operation)
        })();
        edit.fault = result.as_ref().err().cloned();
        match result {
            Ok(()) => self.start_shape_change(None, move |root, document| {
                block_mesh::paint_face(root, document, index, &mesh, &materials)
            }),
            Err(why) => self.result(Err(why)),
        }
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
        if self.saves.shape_save.is_some() {
            return false;
        }
        let own = view.stand(document, index).axes;
        let Some(edit) = view.shape_edit.as_mut() else {
            return false;
        };
        let place: Affine3 = document.world3(index).into();
        let back = place.inverse();
        if !back.is_finite() {
            return false;
        }
        let sight = view.stage.sight(area);
        let ray = sight.ray(point);
        if let Some(stand) = edit.stand(place, own) {
            let mut handles = Handles::default();
            gizmos3d::move_axes(&sight, &stand, edit.axes(), &Theme::default(), &mut handles, |axis| axis);
            if let Some(handle) = handles.at(point) {
                if edit.grab(stand, handle.id, ray) {
                    view.take_hold(Hold::ShapeEdit, point);
                }
                return true;
            }
        }
        let local = (back.transform_point3(ray.0), back.transform_vector3(ray.1));
        let Some((face, _)) = pick_face(&edit.mesh, local) else {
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
        if matches!(nearest, Some(Selection::Face(_)))
            && let Some(stand) = edit.stand(place, own)
            && edit.grab(stand, 0, ray)
        {
            view.take_hold(Hold::ShapeEdit, point);
        }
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
        if let Some(key) = typed {
            if key == '\u{8}' {
                drag.typed.pop();
            } else {
                drag.typed.push(key);
            }
        }
        let back: Affine3 = document.world3(index).inverse().into();
        let distance = if drag.typed.is_empty() {
            let Some(at) = line_meets(view.stage.ray(point, area), drag.at, drag.direction) else {
                return;
            };
            stepped(at - drag.from, view.grid.filter(|_| !free))
        } else if let Ok(distance) = drag.typed.parse::<f32>() {
            if !distance.is_finite() { return; }
            distance
        } else {
            return;
        };
        drag.distance = distance;
        let delta = back.transform_vector3(drag.direction * distance);
        let mut mesh = edit.mesh.clone();
        let result = if distance.abs() < 1e-5 {
            Ok(())
        } else if drag.extrude {
            block_mesh::apply(&mut mesh, selected, Operation::Extrude(delta.length().copysign(distance)))
        } else {
            block_mesh::apply(&mut mesh, selected, Operation::Move(delta))
        };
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
            Err(why) => {
                drag.draft = None;
                components3d::end_building_preview(&mut view.scene.world);
                edit.fault = Some(why);
            }
        }
        components3d::show_buildings(&mut view.scene.world);
    }

    pub(super) fn end_shape(&mut self, keep: bool) {
        let index = self.selected();
        let Some(view) = self.view3d.get_mut() else { return };
        let Some(drag) = view.shape_edit.as_mut().and_then(|edit| edit.drag.take()) else {
            return;
        };
        if keep && let Some((index, mesh)) = index.zip(drag.draft) {
            let visual = (mesh.clone(), drag.direction * drag.distance);
            self.start_shape_change(None, move |root, document| {
                block_mesh::save(root, document, index, &mesh)
            });
            if self.shape_saving_path().is_some() {
                if let Some(view) = self.view3d.get_mut() {
                    view.shape_draft = Some(visual);
                }
                return;
            }
            if let Some(view) = self.view3d.get_mut() {
                components3d::end_building_preview(&mut view.scene.world);
            }
        } else {
            components3d::end_building_preview(&mut view.scene.world);
        }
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

impl ShapeEdit {
    fn grab(&mut self, stand: gizmos3d::Stand, axis: usize, ray: (Vec3, Vec3)) -> bool {
        let direction = stand.axes * gizmos3d::unit(axis);
        let Some(from) = line_meets(ray, stand.at, direction) else { return false };
        self.drag = Some(Drag {
            at: stand.at,
            axis,
            direction,
            from,
            extrude: self.axes() == 1,
            distance: 0.0,
            typed: String::new(),
            draft: None,
        });
        true
    }
}

impl Drag {
    fn says(&self) -> String {
        if self.typed.is_empty() {
            format!("{:+.2} m", self.distance)
        } else {
            format!("{} m", self.typed)
        }
    }
}

impl Viewport3D {
    pub(super) fn shape_busy(&self) -> bool {
        self.shape_writing || self.shape_target.as_ref().is_some_and(|target| target.reading.is_some())
    }

    pub(super) fn shape_lines(&self) -> Option<Vec<Line>> {
        if let Some(edit) = &self.shape_edit {
            let mut lines = edit.lines();
            if self.shape_writing && let Some(footer) = lines.last_mut() {
                *footer = Line::Said(CLOSE, "Saving shape…".into(), "");
            }
            return Some(lines);
        }
        if self.shape_writing {
            return Some(vec![Line::Title("Edit Shape"), Line::Note("Saving shape…".into())]);
        }
        let target = self.shape_target.as_ref()?;
        let note = target.unreadable.as_ref().map_or("Reading shape…", |(_, why)| why);
        Some(vec![
            Line::Title("Edit Shape"),
            Line::Note(note.into()),
            Line::Said(CLOSE, "Close Shape Tools".into(), "Return to the scene tools"),
        ])
    }

    pub(super) fn clear_shape_tools(&mut self) {
        self.shape_target = None;
        self.shape_draft = None;
        if self.shape_edit.take().is_some_and(|edit| edit.drag.is_some()) {
            components3d::end_building_preview(&mut self.scene.world);
        }
    }

    pub(super) fn shape_handles(
        &self,
        over: &mut OverScene,
        document: &super::super::document::Document,
        index: usize,
        sight: &CameraSight,
        theme: &Theme,
    ) -> Option<String> {
        let edit = self.shape_edit.as_ref()?;
        let mut stand = edit.stand(document.world3(index).into(), self.stand(document, index).axes)?;
        if let Some(drag) = &edit.drag {
            stand.at += drag.direction * drag.distance;
            over.held = Some(Grasp::Shape(drag.axis));
        }
        if let Some((_, offset)) = &self.shape_draft {
            stand.at += *offset;
        }
        gizmos3d::move_axes(sight, &stand, edit.axes(), theme, &mut over.handles, Grasp::Shape);
        edit.drag.as_ref().map(|drag| drag.says())
    }

    pub(super) fn shape_outlines(&self, place: Affine3, theme: &Theme) -> Vec<Shape> {
        let Some(edit) = self.shape_edit.as_ref() else {
            return Vec::new();
        };
        let mesh = edit
            .drag
            .as_ref()
            .and_then(|drag| drag.draft.as_ref())
            .or_else(|| self.shape_draft.as_ref().map(|(mesh, _)| mesh))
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
                .lined(1.0, theme.muted)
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::script_saved_tests::Shown;
    use horizon::blockout3d::BlockSpec;
    use std::time::Duration;

    const SCENE: &str = r#"scene 3d
entity Block { BlockMesh3D shape { mesh: "old.block.json" } }
"#;

    fn shape() -> (tempfile::TempDir, Shown) {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("Block.scene.hor");
        let mut doc = Document::parse(path, SCENE.into()).unwrap();
        let mesh = PolygonMesh::from_triangles(&BlockSpec::default().mesh()).unwrap();
        block_mesh::save(folder.path(), &mut doc, 0, &mesh).unwrap();
        let mut shown = Shown::new(&doc.source);
        let view = shown.view_mut();
        view.document = Some(doc);
        view.project = Some(folder.path().to_path_buf());
        view.choose(vec![0]);
        shown.look();
        (folder, shown)
    }

    fn open(shown: &mut Shown) {
        shown.view_mut().edit_shape();
        let until = Instant::now() + Duration::from_secs(10);
        loop {
            let view = shown.view_mut();
            view.follow_shape();
            if view.view3d.get_mut().as_ref().unwrap().shape_edit.is_some() {
                break;
            }
            assert!(Instant::now() < until, "the saved shape did not open");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    #[test]
    fn shape_edit_and_ruler_close_each_other() {
        use super::super::Chip;
        let (_root, mut shown) = shape();
        shown.view_mut().press_3d(Chip::Ruler);
        open(&mut shown);
        let stage = shown.view_mut().view3d.get_mut().as_ref().unwrap();
        assert!(stage.shape_edit.is_some() && !stage.ruler.active);

        shown.view_mut().press_3d(Chip::Ruler);
        let stage = shown.view_mut().view3d.get_mut().as_ref().unwrap();
        assert!(stage.ruler.active && stage.shape_edit.is_none());
    }

    #[test]
    fn selecting_a_shape_and_closing_its_tools_leave_the_entity_handles_available() {
        let (_root, mut shown) = shape();
        assert!(shown.view_mut().view3d.get_mut().as_ref().unwrap().shape_edit.is_none());
        open(&mut shown);
        shown.view_mut().press_shape(Part::Press(CLOSE));
        shown.frame();
        assert!(shown.view_mut().view3d.get_mut().as_ref().unwrap().shape_target.is_none());
        open(&mut shown);
    }

    #[test]
    fn accepted_panel_operations_save_once_and_undo_to_the_same_file() {
        for (part, selected) in [
            (EXTRUDE, Selection::Face(0)),
            (INSET, Selection::Face(0)),
            (BEVEL, Selection::Edge(0, 0)),
            (CUT, Selection::Face(0)),
            (DELETE, Selection::Corner(0)),
        ] {
            let (root, mut shown) = shape();
            open(&mut shown);
            let before = shown.source();
            let view = shown.view_mut();
            let edit = view.view3d.get_mut().as_mut().unwrap().shape_edit.as_mut().unwrap();
            edit.selection = Some(if part == BEVEL {
                let corners = &edit.mesh.faces[0].corners;
                Selection::Edge(corners[0], corners[1])
            } else {
                selected
            });
            view.press_shape(Part::Press(part));
            assert!(view.saves.shape_save.is_some(), "operation {part}");
            assert_eq!(view.document.as_ref().unwrap().source, before, "no file reference before the write");
            let until = Instant::now() + Duration::from_secs(10);
            while !view.finish_shape_change() {
                assert!(Instant::now() < until, "operation {part} did not finish");
                std::thread::sleep(Duration::from_millis(1));
            }
            let doc = view.document.as_mut().unwrap();
            assert_ne!(doc.source, before, "operation {part}");
            let written = block_mesh::file(doc, 0).unwrap();
            block_mesh::read(root.path(), &written).unwrap();
            doc.undo();
            assert_eq!(doc.source, before, "operation {part}");
        }
    }

    #[test]
    fn refusing_to_delete_a_box_face_leaves_the_file_and_explains_why() {
        let (_root, mut shown) = shape();
        open(&mut shown);
        let before = shown.source();
        let view = shown.view_mut();
        view.view3d.get_mut().as_mut().unwrap().shape_edit.as_mut().unwrap().selection = Some(Selection::Face(0));
        view.press_shape(Part::Press(DELETE));
        assert_eq!(view.document.as_ref().unwrap().source, before);
        let shape = view.view3d.get_mut().as_ref().unwrap();
        assert!(view.saves.shape_save.is_none());
        assert!(shape.shape_edit.as_ref().unwrap().fault.is_some());
    }


    #[test]
    fn dragging_a_face_in_a_large_scene_takes_under_sixteen_milliseconds() {
        use horizon::scene_view::ViewCamera;

        let (_root, mut shown) = shape();
        let mut text = shown.source();
        for number in 0..1000 {
            text.push_str(&format!("entity Marker{number} {{ position: ({number}, 0, 20) }}\n"));
        }
        shown.view_mut().document.as_mut().unwrap().change_text(text).unwrap();
        shown.frame();
        open(&mut shown);
        let view = shown.view_mut();
        let viewport = view.view3d.get_mut().as_mut().unwrap();
        let edit = viewport.shape_edit.as_mut().unwrap();
        edit.selection = Some(Selection::Face(0));
        let stand = edit.stand(Affine3::IDENTITY, Quat::IDENTITY).unwrap();
        let normal = stand.axes * Vec3::X;
        let side = normal.any_orthonormal_vector();
        let eye = ViewCamera::towards(stand.at + normal * 6.0 + side * 4.0, stand.at);
        let area = Rect::new(0.0, 0.0, 1280.0, 720.0);
        let sight = eye.sight(area);
        viewport.stage.camera = eye;
        assert!(edit.grab(stand, 0, sight.ray(area.center())));
        let mut samples = [0.0; 7];
        for (n, sample) in samples.iter_mut().enumerate() {
            let to = sight.on_screen(stand.at + normal * (0.1 + n as f32 * 0.03)).unwrap();
            let began = Instant::now();
            view.drag_shape(to, area, true, None);
            let viewport = view.view3d.get_mut().as_ref().unwrap();
            assert!(viewport.shape_edit.as_ref().unwrap().drag.as_ref().unwrap().draft.is_some());
            *sample = began.elapsed().as_secs_f64() * 1000.0;
        }
        samples.sort_by(f64::total_cmp);
        eprintln!("Moving a face in a scene with 1000 other entities took {:.2} ms (median)", samples[3]);
        assert!(samples[3] < 16.0);
    }


    #[test]
    fn saving_a_scene_waits_for_its_pending_shape_file() {
        let (root, mut shown) = shape();
        open(&mut shown);
        let (locked, ready) = channel();
        let disk = std::thread::spawn(move || {
            let _writer = EngineWorkspaceView::hold_project_writer();
            locked.send(()).unwrap();
            std::thread::sleep(Duration::from_millis(100));
        });
        ready.recv().unwrap();
        let view = shown.view_mut();
        let doc = view.document.as_mut().unwrap();
        let before = doc.source.clone();
        std::fs::write(&doc.path, &before).unwrap();
        doc.now_on_disk(&before);
        view.view3d.get_mut().as_mut().unwrap().shape_edit.as_mut().unwrap().selection = Some(Selection::Face(0));
        view.press_shape(Part::Press(EXTRUDE));
        let lines = view.view3d.get_mut().as_ref().unwrap().shape_lines().unwrap();
        assert!(matches!(lines.last(), Some(Line::Said(_, label, _)) if label == "Saving shape\u{2026}"));
        assert_eq!(view.unsaved_documents(), ["Block.scene.hor"]);
        assert!(view.save());
        let doc = view.document.as_ref().unwrap();
        let file = block_mesh::file(doc, 0).unwrap();
        assert_ne!(doc.source, before);
        assert_eq!(std::fs::read_to_string(&doc.path).unwrap(), doc.source);
        assert!(block_mesh::read(root.path(), &file).is_ok());
        disk.join().unwrap();
    }

    #[test]
    fn a_completed_shape_save_does_not_overwrite_a_changed_scene() {
        let (_root, mut shown) = shape();
        open(&mut shown);
        let view = shown.view_mut();
        view.view3d.get_mut().as_mut().unwrap().shape_edit.as_mut().unwrap().selection = Some(Selection::Face(0));
        view.press_shape(Part::Press(EXTRUDE));
        let doc = view.document.as_mut().unwrap();
        let changed = format!("{}\nentity Other {{}}\n", doc.source);
        doc.change_text(changed.clone()).unwrap();
        let (_, _, result) = view.take_shape_change(None).unwrap();
        assert!(result.unwrap_err().contains("The scene changed"));
        assert_eq!(view.document.as_ref().unwrap().source, changed);
    }


    #[test]
    fn selecting_faces_edges_and_corners_then_typing_on_an_axis_can_be_cancelled() {
        use horizon::scene_view::ViewCamera;
        use horizon_input::{InputEvent, Key};

        let (_root, mut shown) = shape();
        open(&mut shown);
        let before = shown.source();
        let area = Rect::new(0.0, 0.0, 1280.0, 720.0);
        let view = shown.view_mut();
        let viewport = view.view3d.get_mut().as_mut().unwrap();
        let edit = viewport.shape_edit.as_ref().unwrap();
        let [a, b, c, d] = edit.mesh.faces[0].corners.as_slice() else { panic!("box face"); };
        let [a, b, c, d] = [a, b, c, d].map(|&id| edit.mesh.vertices[id as usize]);
        let centre = (a + b + c + d) * 0.25;
        let normal = edit.mesh.face_normal(0).unwrap();
        let side = normal.any_orthonormal_vector();
        let eye = ViewCamera::towards(centre + normal * 4.0 + side * 2.0, centre);
        let sight = eye.sight(area);
        viewport.stage.camera = eye;

        for (mode, point) in [(0, centre), (1, (a + b) * 0.5), (2, a)] {
            view.press_shape(Part::Pick(PART, mode));
            let point = sight.on_screen(point.lerp(centre, 0.025)).unwrap();
            assert!(view.begin_shape(point, area));
            let picked = view.view3d.get_mut().as_ref().unwrap().shape_edit.as_ref().unwrap().selection;
            assert!(matches!((mode, picked), (0, Some(Selection::Face(_))) | (1, Some(Selection::Edge(_, _))) | (2, Some(Selection::Corner(_)))));
            view.end_shape(false);
            view.view3d.get_mut().as_mut().unwrap().let_go();
        }

        view.press_shape(Part::Pick(PART, 0));
        assert!(view.begin_shape(sight.on_screen(centre).unwrap(), area));
        view.end_shape(false);
        view.view3d.get_mut().as_mut().unwrap().let_go();
        let point = centre + normal * gizmos3d::arrow(&sight, centre) * 0.65;
        let pointer = sight.on_screen(point).unwrap();
        assert!(view.begin_shape(pointer, area));
        view.drag_shape(pointer, area, true, Some('1'));
        let edit = view.view3d.get_mut().as_ref().unwrap().shape_edit.as_ref().unwrap();
        let drag = edit.drag.as_ref().unwrap();
        assert_eq!(drag.axis, 0);
        assert_eq!(drag.distance, 1.0);
        assert!(drag.draft.is_some());
        shown.send(InputEvent::key(Key::Escape, true));
        let view = shown.view_mut();
        assert!(view.view3d.get_mut().as_ref().unwrap().shape_edit.as_ref().unwrap().drag.is_none());
        assert_eq!(shown.source(), before);
    }


    #[test]
    fn changing_documents_puts_away_each_building_tool() {
        let (root, mut shown) = shape();
        open(&mut shown);
        let view = shown.view_mut();
        let viewport = view.view3d.get_mut().as_mut().unwrap();
        viewport.turn_to(&root.path().join("Second.scene.hor"));
        assert!(viewport.shape_target.is_none() && viewport.shape_edit.is_none());

        view.begin_art();
        let viewport = view.view3d.get_mut().as_mut().unwrap();
        assert!(viewport.art.is_some());
        viewport.turn_to(&root.path().join("Third.scene.hor"));
        assert!(viewport.art.is_none());

        view.begin_kit();
        let viewport = view.view3d.get_mut().as_mut().unwrap();
        assert!(viewport.kit.is_some());
        viewport.turn_to(&root.path().join("Fourth.scene.hor"));
        assert!(viewport.kit.is_none());
    }


    #[test]
    fn saving_aside_then_switching_tabs_finishes_the_original_scene() {
        let (root, mut shown) = shape();
        open(&mut shown);
        let view = shown.view_mut();
        let original = view.document.as_ref().unwrap().path.clone();
        let before = view.document.as_ref().unwrap().source.clone();
        std::fs::write(&original, &before).unwrap();
        view.document.as_mut().unwrap().now_on_disk(&before);
        let other = root.path().join("Other.scene.hor");
        let other_source = "scene 2d\nentity Other {}\n";
        std::fs::write(&other, other_source).unwrap();

        let (locked, ready) = channel();
        let disk = std::thread::spawn(move || {
            let _writer = EngineWorkspaceView::hold_project_writer();
            locked.send(()).unwrap();
            std::thread::sleep(Duration::from_millis(100));
        });
        ready.recv().unwrap();
        let edit = view.view3d.get_mut().as_mut().unwrap().shape_edit.as_mut().unwrap();
        edit.selection = Some(Selection::Face(0));
        view.press_shape(Part::Press(EXTRUDE));
        assert!(view.save_aside());
        assert_eq!(std::fs::read_to_string(&original).unwrap(), before);
        view.load(other.clone());
        let viewport = view.view3d.get_mut().as_ref().unwrap();
        assert_eq!(viewport.path, original);
        assert!(viewport.shape_writing);
        view.finish_saves().unwrap();
        let viewport = view.view3d.get_mut().as_ref().unwrap();
        assert!(!viewport.shape_writing);
        assert!(viewport.shape_draft.is_none());
        let updated = std::fs::read_to_string(&original).unwrap();
        assert_ne!(updated, before);
        assert_eq!(std::fs::read_to_string(&other).unwrap(), other_source);
        assert_eq!(view.document.as_ref().unwrap().source, other_source);
        view.load(original);
        assert_eq!(view.document.as_ref().unwrap().source, updated);
        assert!(view.saves_tick().0.into_iter().any(|news| matches!(news, crate::engine::saves::SaveNews::Saved(_))));
        disk.join().unwrap();
    }

    #[test]
    fn a_failed_shape_write_is_reported_before_close_or_save() {
        for close in [true, false] {
            let (root, mut shown) = shape();
            open(&mut shown);
            let view = shown.view_mut();
            let doc = view.document.as_mut().unwrap();
            let before = doc.source.clone();
            std::fs::write(&doc.path, &before).unwrap();
            doc.now_on_disk(&before);
            let shapes = root.path().join("Block.scene.hor.shapes");
            std::fs::rename(&shapes, root.path().join("saved-shapes")).unwrap();
            std::fs::write(&shapes, "A file where the shape folder should be.").unwrap();
            view.view3d.get_mut().as_mut().unwrap().shape_edit.as_mut().unwrap().selection = Some(Selection::Face(0));
            view.press_shape(Part::Press(EXTRUDE));
            if close {
                let error = view.finish_saves().unwrap_err();
                assert!(error.contains(".shapes"), "{error}");
                assert!(view.finish_saves().is_ok());
            } else {
                assert!(!view.save());
            }
            let doc = view.document.as_ref().unwrap();
            assert_eq!(doc.source, before);
            assert_eq!(std::fs::read_to_string(&doc.path).unwrap(), before);
        }
    }

    #[test]
    fn an_already_reported_shape_failure_does_not_block_a_later_save() {
        let (root, mut shown) = shape();
        open(&mut shown);
        let view = shown.view_mut();
        let doc = view.document.as_mut().unwrap();
        let before = doc.source.clone();
        std::fs::write(&doc.path, &before).unwrap();
        doc.now_on_disk(&before);
        let shapes = root.path().join("Block.scene.hor.shapes");
        std::fs::rename(&shapes, root.path().join("saved-shapes")).unwrap();
        std::fs::write(&shapes, "A file where the shape folder should be.").unwrap();
        view.view3d.get_mut().as_mut().unwrap().shape_edit.as_mut().unwrap().selection = Some(Selection::Face(0));
        view.press_shape(Part::Press(EXTRUDE));
        let until = Instant::now() + Duration::from_secs(10);
        while !view.finish_shape_change() {
            assert!(Instant::now() < until);
            std::thread::sleep(Duration::from_millis(1));
        }
        let doc = view.document.as_mut().unwrap();
        let changed = format!("{before}\nentity Other {{}}\n");
        doc.change_text(changed.clone()).unwrap();
        let path = doc.path.clone();
        assert!(view.save());
        assert_eq!(std::fs::read_to_string(path).unwrap(), changed);
        assert!(view.finish_saves().is_ok());
    }
}
