use std::path::Path;

use glam::{Affine3A, Quat, Vec2, Vec3};
use horizon::components3d::KitPiece3D;
use horizon::scene::{EntityId, Spatial, Transform3D, World};
use horizon_core::Rect;
use horizon_ui::{Theme, overlay::Shape};

use super::super::document::{Document, Place3, stem_of};
use super::super::{EngineWorkspaceView, gizmos3d};
use super::scattering::Offers;
use super::tool_panel::{Line, Part};
use super::{Hold, Viewport3D, plane_meets};

pub(super) const PALETTE: u8 = 130;
const MODE: u8 = 131;
const TURN: u8 = 132;
const CLOSE: u8 = 133;
const SIDES: [Vec3; 6] = [
    Vec3::X,
    Vec3::NEG_X,
    Vec3::Y,
    Vec3::NEG_Y,
    Vec3::Z,
    Vec3::NEG_Z,
];
const MOST: usize = 256;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub(in crate::engine) enum Layout {
    #[default]
    Piece,
    Row,
    Area,
}

#[derive(Default)]
pub(super) struct Kit {
    file: String,
    piece: Option<KitPiece3D>,
    ghost: Option<EntityId>,
    turn: u8,
    layout: Layout,
    first: Option<Vec3>,
    last: Option<Vec3>,
    snapped: Option<Vec3>,
}

impl Kit {
    pub fn lines(&self) -> Vec<Line> {
        let name = if self.file.is_empty() {
            "Choose a piece"
        } else {
            stem_of(&self.file)
        };
        let layout = match self.layout {
            Layout::Piece => 0,
            Layout::Row => 1,
            Layout::Area => 2,
        };
        let mut lines = vec![
            Line::Title("Building Kit"),
            Line::Menu(
                PALETTE,
                "Piece",
                name.into(),
                "Choose a prefab with KitPiece3D",
            ),
            Line::Pick(
                MODE,
                &["Piece", "Row", "Area"],
                layout,
                "How dragging places pieces",
            ),
            Line::Buttons(vec![
                (CLOSE, "Done".into(), "Put away the kit"),
                (TURN, "Turn 90 deg".into(), "Rotate the piece (R)"),
            ]),
        ];
        if self.snapped.is_some() {
            lines.push(Line::Note("Matching kit connection".into()));
        }
        lines
    }
}

/// The dimensions and connection names of a prefab, without requiring any cooked geometry.
pub(in crate::engine) fn piece(root: &Path, file: &str) -> Result<KitPiece3D, String> {
    use horizon::render3d::nanite::mesh3d::import::FolderFiles;
    let path = FolderFiles::in_project(root, file)
        .and_then(|files| files.resolve(file))
        .map_err(|why| why.to_string())?;
    let document = Document::load_alone(&path)?;
    if !document.is_3d() || !document.format.prefab() {
        return Err("A kit piece is a 3D prefab.".into());
    }
    let index = document
        .root_of_prefab()
        .ok_or("The prefab has no root entity.")?;
    let mut scene = super::super::world3d::DocumentWorld3D::new(root);
    scene.read(&document);
    let selected = scene
        .id_of(index)
        .and_then(|id| scene.world.get::<KitPiece3D>(id))
        .ok_or("The root of the prefab needs KitPiece3D.")?;
    valid_piece(selected)?;
    Ok(selected.clone())
}

fn valid_piece(piece: &KitPiece3D) -> Result<(), String> {
    if !piece.size.is_finite() || piece.size.min_element() < 0.01 || piece.sides.len() > 6 {
        return Err("A kit piece needs positive dimensions and up to six connection names.".into());
    }
    Ok(())
}

pub(in crate::engine) fn placements(
    piece: &KitPiece3D,
    turn: u8,
    layout: Layout,
    first: Vec3,
    last: Vec3,
) -> Result<Vec<Place3>, String> {
    valid_piece(piece)?;
    if !first.is_finite() || !last.is_finite() {
        return Err("Give finite positions for the kit.".into());
    }
    let yaw = f32::from(turn % 4) * 90.0;
    let rotation = Quat::from_rotation_y(yaw.to_radians());
    let by = rotation.inverse() * (last - first);
    let mut length = (by.x / piece.size.x).round();
    let mut depth = (by.z / piece.size.z).round();
    match layout {
        Layout::Piece => {
            length = 0.0;
            depth = 0.0;
        }
        Layout::Row if depth.abs() > length.abs() => length = 0.0,
        Layout::Row => depth = 0.0,
        Layout::Area => {}
    }
    if (length.abs() + 1.0) * (depth.abs() + 1.0) > MOST as f32 {
        return Err("Place up to 256 pieces in one row or area.".into());
    }
    let sign = |delta: f32| if delta < 0.0 { -1.0 } else { 1.0 };
    let mut poses = Vec::new();
    for row in 0..=depth.abs() as usize {
        for col in 0..=length.abs() as usize {
            let offset = Vec3::new(
                col as f32 * piece.size.x * sign(length),
                0.0,
                row as f32 * piece.size.z * sign(depth),
            );
            poses.push(Place3 {
                position: first + rotation * offset,
                rotation: Vec3::new(0.0, yaw, 0.0),
                scale: Vec3::ONE,
            });
        }
    }
    Ok(poses)
}

/// A socket is at the centre of a side. The origin in the kit prefab is centred in X/Z and at its base in Y.
fn socket(piece: &KitPiece3D, side: usize) -> Vec3 {
    Vec3::Y * piece.size.y * 0.5 + SIDES[side] * piece.size * 0.5
}

pub(in crate::engine) fn snap(
    world: &World,
    ignore: Option<EntityId>,
    piece: &KitPiece3D,
    turn: u8,
    point: Vec3,
    reach: f32,
) -> Option<Vec3> {
    let turn = Quat::from_rotation_y((f32::from(turn % 4) * 90.0).to_radians());
    let mut best: Option<(f32, Vec3)> = None;
    for (id, other) in world.query::<KitPiece3D>() {
        if ignore == Some(id) || !world.hierarchy_enabled(id) || valid_piece(other).is_err() {
            continue;
        }
        let Some(place) = world.world_matrix(id) else {
            continue;
        };
        for (other_side, name) in other
            .sides
            .iter()
            .take(6)
            .enumerate()
            .filter(|(_, name)| !name.is_empty())
        {
            let direction = place
                .transform_vector3(SIDES[other_side])
                .normalize_or_zero();
            let socket_at = place.transform_point3(socket(other, other_side));
            for (side, same) in piece.sides.iter().take(6).enumerate() {
                if same != name || (turn * SIDES[side]).dot(direction) > -0.99 {
                    continue;
                }
                let to = socket_at - turn * socket(piece, side);
                let distance = point.distance_squared(to);
                if distance <= reach * reach && best.is_none_or(|(best, _)| distance < best) {
                    best = Some((distance, to));
                }
            }
        }
    }
    best.map(|(_, at)| at)
}

impl EngineWorkspaceView {
    pub(in super::super) fn begin_kit(&mut self) {
        let Some(view) = self.view3d.get_mut() else {
            return;
        };
        if self.running {
            return;
        }
        view.kit.get_or_insert_default();
        view.art = None;
        self.offer(Offers::Kit);
    }

    pub(super) fn kit_offers(&self) -> Vec<(String, String)> {
        let Some(root) = &self.project else {
            return Vec::new();
        };
        let view = self.view3d.borrow();
        let folder = view
            .as_ref()
            .and_then(|view| view.kit.as_ref())
            .map(|kit| &kit.file)
            .filter(|asset| !asset.is_empty())
            .and_then(|asset| Path::new(asset).parent());
        let dock = self.dock();
        let all = dock
            .files
            .iter()
            .filter(|path| path.to_string_lossy().ends_with(".prefab.hor"))
            .filter_map(|path| {
                let file = self.reference(path);
                // Read only the declarations here. Geometry is loaded for the piece when it is chosen.
                let document = Document::load_alone(&root.join(&file)).ok()?;
                let index = document.root_of_prefab()?;
                document.entities[index].component("KitPiece3D")?;
                Some(file)
            });
        let mut files = all.collect::<Vec<_>>();
        files.sort_by_key(|file| {
            (
                folder.is_some_and(|folder| Path::new(file).parent() != Some(folder)),
                file.clone(),
            )
        });
        files.into_iter().map(|file| (file.clone(), file)).collect()
    }

    pub(super) fn take_kit(&mut self, file: &str) {
        let (Some(root), Some(view)) = (&self.project, self.view3d.get_mut()) else {
            return;
        };
        let result = piece(root, file).and_then(|piece| {
            let ghost = view.scene.preview_prefab(file)?;
            let kit = view.kit.get_or_insert_default();
            if let Some(old) = kit.ghost.replace(ghost) {
                view.scene.world.destroy(old);
            }
            kit.file = file.into();
            kit.piece = Some(piece);
            view.scene.world.set_entity_enabled(ghost, false);
            Ok(())
        });
        self.result(result);
    }

    pub(super) fn press_kit(&mut self, action: Part) {
        if action == Part::Press(PALETTE) {
            return self.offer(Offers::Kit);
        }
        let Some(view) = self.view3d.get_mut() else {
            return;
        };
        let Some(kit) = &mut view.kit else { return };
        match action {
            Part::Pick(MODE, mode) => {
                kit.layout = [Layout::Piece, Layout::Row, Layout::Area][usize::from(mode)]
            }
            Part::Press(TURN) => kit.turn = (kit.turn + 1) % 4,
            Part::Press(CLOSE) => view.clear_kit(),
            _ => {}
        }
    }

    pub(super) fn kit_key(&mut self, key: super::Key, point: Option<Vec2>, area: Rect) -> bool {
        if self
            .view3d
            .get_mut()
            .as_ref()
            .is_none_or(|view| view.kit.is_none())
        {
            return false;
        }
        match key {
            super::Key::R => {
                self.press_kit(Part::Press(TURN));
                if let Some(point) = point {
                    self.move_kit(point, area);
                }
            }
            super::Key::Escape => self.press_kit(Part::Press(CLOSE)),
            _ => return false,
        }
        true
    }

    pub(super) fn begin_kit_place(&mut self, pointer: Vec2, area: Rect) -> bool {
        if !self.move_kit(pointer, area) {
            return false;
        }
        let Some(view) = self.view3d.get_mut() else {
            return false;
        };
        let Some(kit) = &mut view.kit else {
            return false;
        };
        kit.first = kit.last;
        view.take_hold(Hold::Kit, pointer);
        true
    }

    pub(super) fn move_kit(&mut self, pointer: Vec2, area: Rect) -> bool {
        let Some(view) = self.view3d.get_mut() else {
            return false;
        };
        let Some(kit) = &mut view.kit else {
            return false;
        };
        let Some(piece) = &kit.piece else {
            return false;
        };
        let ray = view.stage.ray(pointer, area);
        let height = kit.first.map_or(0.0, |at| at.y);
        let Some(at) = plane_meets(ray, Vec3::Y * height, Vec3::Y) else {
            return false;
        };
        let grid = view.grid.unwrap_or(0.05);
        let here = Vec3::new(
            (at.x / grid).round() * grid,
            height,
            (at.z / grid).round() * grid,
        );
        kit.snapped = snap(
            &view.scene.world,
            kit.ghost,
            piece,
            kit.turn,
            here,
            grid.max(0.35) * 1.5,
        );
        kit.last = Some(kit.snapped.unwrap_or(here));
        if let Some(ghost) = kit.ghost {
            let rotation = Quat::from_rotation_y((kit.turn as f32 * 90.0).to_radians());
            let pose = Transform3D {
                position: kit.last.unwrap_or(here),
                rotation,
                ..Default::default()
            };
            view.scene.world.set_spatial(ghost, Spatial::D3(pose));
            view.scene.world.set_entity_enabled(ghost, true);
            view.scene.world.snap(ghost);
        }
        true
    }

    pub(super) fn end_kit(&mut self, keep: bool) {
        let (Some(document), Some(view)) = (&mut self.document, self.view3d.get_mut()) else {
            return;
        };
        let Some(kit) = &mut view.kit else { return };
        let (Some(piece), Some(first), Some(last)) = (&kit.piece, kit.first.take(), kit.last)
        else {
            return;
        };
        if !keep {
            return;
        }
        let result = placements(piece, kit.turn, kit.layout, first, last)
            .and_then(|poses| document.place_prefabs(None, &kit.file, stem_of(&kit.file), &poses));
        self.result(result);
    }
}

impl Viewport3D {
    pub(super) fn clear_kit(&mut self) {
        if let Some(ghost) = self.kit.take().and_then(|kit| kit.ghost) {
            self.scene.world.destroy(ghost);
        }
    }

    pub(super) fn kit_shapes(&self, theme: &Theme) -> Vec<Shape> {
        let Some(kit) = &self.kit else {
            return Vec::new();
        };
        let (Some(piece), Some(first), Some(last)) = (&kit.piece, kit.first, kit.last) else {
            return Vec::new();
        };
        let Ok(poses) = placements(piece, kit.turn, kit.layout, first, last) else {
            return Vec::new();
        };
        let key = piece.size * 0.5;
        poses
            .into_iter()
            .map(|pose| {
                let matrix = pose.matrix() * Affine3A::from_translation(Vec3::Y * key.y);
                gizmos3d::edges((matrix, key), theme)
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_row_of_twenty_rotated_pieces_uses_the_local_length() {
        let piece = KitPiece3D::default();
        let result = placements(&piece, 1, Layout::Row, Vec3::ZERO, Vec3::NEG_Z * 38.0).unwrap();
        assert_eq!(result.len(), 20);
        assert!(result[19].position.distance(Vec3::NEG_Z * 38.0) < 0.001);
    }

    #[test]
    fn rotated_right_side_matches_the_neighbours_front_and_keeps_the_base_height() {
        let mut world = World::new();
        let id = world.spawn("Existing");
        let piece = KitPiece3D {
            sides: ["", "", "", "", "", "wall"].map(str::to_owned).to_vec(),
            ..KitPiece3D::default()
        };
        world.add(id, piece.clone());
        world.set_spatial(id, Spatial::D3(Transform3D::at(Vec3::Y * 2.0)));
        let part = KitPiece3D {
            sides: ["", "wall"].map(str::to_owned).to_vec(),
            ..piece
        };
        let target = Vec3::new(0.0, 2.0, -1.125);
        assert!(
            snap(&world, None, &part, 1, target, 0.2)
                .unwrap()
                .distance(target)
                < 0.001
        );
    }
}
